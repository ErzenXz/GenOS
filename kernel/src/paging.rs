use core::arch::asm;

use crate::memory::{self, Grant, Kind, Owner, SharedMapping};

const ENTRY_COUNT: usize = 512;
const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
const USER: u64 = 1 << 2;
const HUGE_OR_PAT: u64 = 1 << 7;
const NO_EXECUTE: u64 = 1 << 63;
const TABLE_ADDRESS_MASK: u64 = kernel::cpu_paging::ROOT_ADDRESS_MASK;
const PAGE_2M_ADDRESS_MASK: u64 = 0x000f_ffff_ffe0_0000;
const PAGE_1G_ADDRESS_MASK: u64 = 0x000f_ffff_c000_0000;
#[cfg(feature = "validation-boot")]
pub use kernel::native_image::USER_CODE;
pub use kernel::native_image::{
    PAGE_SIZE, USER_BASE, USER_DATA, USER_STACK_BOTTOM, USER_STACK_GUARD, USER_STACK_PAGES,
    USER_STACK_TOP,
};
const USER_PML4_INDEX: usize = 128;

// This admitted BSP owns one CPU-local record. IRQ exclusion spans hardware
// changes and their read-back publication; emergency entry never mutates it.
static CPU_PAGING: &kernel::cpu_paging::CpuPaging = &crate::cpu::BSP.paging;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AddressSpace {
    root: u64,
    authority: Grant,
    owner: Owner,
}

impl AddressSpace {
    pub const fn root(self) -> u64 {
        self.root
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PagingError {
    OutOfMemory,
    MissingMapping,
    InvalidAddress,
    AddressInUse,
    ActiveAddressSpace,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AddressSpaceSwitchBenchmark {
    pub samples: u32,
    pub min_pair_cycles: u64,
    pub average_pair_cycles: u64,
}

pub fn init_protected_address_space() -> Result<(), PagingError> {
    if crate::arch::interrupts_enabled() || !CPU_PAGING.is_uninitialized() {
        return Err(PagingError::InvalidAddress);
    }
    // This bounded BSP implementation retires translations by CR3 reload. Do
    // not inherit firmware PCIDs/global retention into the ownership contract.
    let mut cr4: u64;
    // SAFETY: CPL0 bootstrap owns the MMU with IF clear. If PCID was enabled,
    // select PCID0 before clearing PCIDE; clearing PGE/PCIDE invalidates retained
    // translations. The subsequent root switch flushes ordinary translations.
    unsafe {
        asm!("mov {}, cr4", out(reg) cr4, options(nostack, preserves_flags));
        if cr4 & (1 << 17) != 0 {
            write_cr3(read_cr3() & TABLE_ADDRESS_MASK);
        }
        cr4 &= !((1 << 7) | (1 << 17));
        asm!("mov cr4, {}", in(reg) cr4, options(nostack, preserves_flags));
        asm!("mov {}, cr4", out(reg) cr4, options(nostack, preserves_flags));
    }
    if cr4 & ((1 << 7) | (1 << 17)) != 0 {
        return Err(PagingError::InvalidAddress);
    }
    crate::serial::println("CPU_TLB_POLICY_READY pcid=off global=off");
    let current = read_cr3() & TABLE_ADDRESS_MASK;
    if current == 0 {
        return Err(PagingError::MissingMapping);
    }
    // SAFETY: loader/firmware provide the live identity-mapped table tree used
    // by this CPU. Reject additional aliases before allocating a private clone.
    if !unsafe { kernel::page_table::identity_mappings(&PhysicalTables, current) } {
        return Err(PagingError::InvalidAddress);
    }
    crate::serial::print("PAGING_CLONE_BEGIN root=0x");
    crate::serial::print_hex(current);
    crate::serial::println("");

    // The firmware map is identity mapped. The clone removes every inherited user bit,
    // producing the supervisor-only template shared by later process roots.
    let allocated_before = memory::allocated_frames();
    let protected = unsafe { clone_table(current, 4)? };
    let table_frames = memory::allocated_frames().saturating_sub(allocated_before);
    // SAFETY: BSP bootstrap owns the live cloned hierarchy with IF clear. Its
    // retained identity mappings cover the running kernel and guarded stacks;
    // no process or other CPU can access these tables during installation.
    unsafe {
        write_cr3(protected);
    }
    CPU_PAGING
        .initialize(protected, read_cr3())
        .expect("bootstrap hardware root mismatch");
    crate::serial::print("PAGING_READY root=0x");
    crate::serial::print_hex(protected);
    crate::serial::print(" tables=");
    crate::serial::print_u64(table_frames);
    crate::serial::println("");
    Ok(())
}

pub fn create_user_address_space() -> Result<AddressSpace, PagingError> {
    let kernel_root = CPU_PAGING
        .sealed_root()
        .ok_or(PagingError::MissingMapping)?;
    let owner = memory::new_owner().ok_or(PagingError::OutOfMemory)?;
    let authority = memory::alloc_frame(owner, Kind::Table).ok_or(PagingError::OutOfMemory)?;
    let root = authority.address();
    // SAFETY: the sealed supervisor tree outlives every process and this new
    // root is exclusively owned and unpublished. Copy values, never references
    // to source entries whose accessed flags the MMU can update.
    unsafe {
        for slot in 0..ENTRY_COUNT {
            write_entry(root, slot, read_entry(kernel_root, slot));
        }
        if read_entry(root, USER_PML4_INDEX) & PRESENT != 0 {
            assert!(
                memory::free_frame(authority),
                "unpublished user root ownership"
            );
            return Err(PagingError::AddressInUse);
        }
    }
    Ok(AddressSpace {
        root,
        authority,
        owner,
    })
}

pub fn map_user_page(
    space: AddressSpace,
    virtual_address: u64,
    grant: Grant,
    writable: bool,
    executable: bool,
) -> Result<(), PagingError> {
    crate::arch::without_interrupts(|| {
        map_user_page_inner(space, virtual_address, grant, writable, executable)
    })
}

/// Share an existing read-only, non-executable user leaf with another root.
/// Both roots must be inactive. The creator retains allocation/quota ownership;
/// the borrower consumes one quota charge and gains only read access. Creator
/// destruction revokes all imports before any source allocation can be reused.
#[allow(dead_code)] // Kernel API; no userspace sharing syscall is advertised.
pub fn map_shared_user_page(
    source: AddressSpace,
    source_address: u64,
    borrower: AddressSpace,
    address: u64,
) -> Result<(), PagingError> {
    crate::arch::without_interrupts(|| {
        if active_root() == source.root || active_root() == borrower.root {
            return Err(PagingError::ActiveAddressSpace);
        }
        let physical =
            user_page(source, source_address, false).ok_or(PagingError::InvalidAddress)?;
        let (_, _, entry) = user_leaf(source, source_address).ok_or(PagingError::InvalidAddress)?;
        // Never export a writable/executable leaf, or re-export an import.
        if entry & (WRITABLE | NO_EXECUTE) != NO_EXECUTE
            || !memory::mapping_matches(source.owner, physical, source_address)
            || !memory::is_live(borrower.authority)
        {
            return Err(PagingError::InvalidAddress);
        }
        let grant = memory::find_grant(source.owner, physical, Kind::User)
            .ok_or(PagingError::InvalidAddress)?;
        let token = memory::begin_shared_mapping(grant, borrower.authority, address)
            .ok_or(PagingError::OutOfMemory)?;
        let result = map_user_page_authorized(borrower, address, grant, false, false, Some(token));
        if result.is_err() {
            // SAFETY: publication failed and rolled back every new table edge;
            // no imported PTE or translation exists. IRQs exclude concurrent use.
            assert!(unsafe { memory::cancel_shared_mapping(token) });
        }
        result
    })
}

/// Creator-authorized revocation of one exact imported leaf. Empty borrower
/// tables stay charged to that root until its ordinary destruction.
#[allow(dead_code)]
pub fn revoke_shared_user_page(
    source: AddressSpace,
    source_address: u64,
    borrower: AddressSpace,
    address: u64,
) -> Result<(), PagingError> {
    crate::arch::without_interrupts(|| {
        if active_root() == source.root || active_root() == borrower.root {
            return Err(PagingError::ActiveAddressSpace);
        }
        let physical =
            user_page(source, source_address, false).ok_or(PagingError::InvalidAddress)?;
        if !memory::mapping_matches(source.owner, physical, source_address) {
            return Err(PagingError::InvalidAddress);
        }
        let token = memory::shared_mapping_at(borrower.owner, physical, address)
            .filter(|token| token.borrower_root() == borrower.authority)
            .ok_or(PagingError::MissingMapping)?;
        let (table, slot, entry) =
            user_leaf(borrower, address).ok_or(PagingError::InvalidAddress)?;
        if entry & TABLE_ADDRESS_MASK != physical || entry & (WRITABLE | NO_EXECUTE) != NO_EXECUTE {
            return Err(PagingError::InvalidAddress);
        }
        // SAFETY: both exact roots are inactive after BSP CR3 retirement;
        // every authority/entry was validated under this IRQ scope. The source
        // primary pin retains the physical page after this borrow is revoked.
        unsafe {
            write_entry(table, slot, 0);
            assert!(
                memory::cancel_shared_mapping(token),
                "validated shared revocation"
            );
        }
        Ok(())
    })
}

fn map_user_page_inner(
    space: AddressSpace,
    virtual_address: u64,
    grant: Grant,
    writable: bool,
    executable: bool,
) -> Result<(), PagingError> {
    map_user_page_authorized(space, virtual_address, grant, writable, executable, None)
}

fn map_user_page_authorized(
    space: AddressSpace,
    virtual_address: u64,
    grant: Grant,
    writable: bool,
    executable: bool,
    shared: Option<SharedMapping>,
) -> Result<(), PagingError> {
    if active_root() == space.root {
        return Err(PagingError::ActiveAddressSpace);
    }
    let physical_address = grant.address();
    let admitted = match shared {
        Some(token) => {
            !writable
                && !executable
                && token.borrower_root() == space.authority
                && token.allocation() == grant
                && memory::shared_mapping_at(space.owner, physical_address, virtual_address)
                    == Some(token)
        }
        None => memory::can_map(grant, space.owner),
    };
    if !memory::is_live(space.authority) || !admitted {
        return Err(PagingError::InvalidAddress);
    }
    if virtual_address & (PAGE_SIZE - 1) != 0
        || physical_address & (PAGE_SIZE - 1) != 0
        || physical_address == 0
        || physical_address & !TABLE_ADDRESS_MASK != 0
        || (writable && executable)
        || !(USER_BASE..USER_BASE + (1 << 39)).contains(&virtual_address)
    {
        return Err(PagingError::InvalidAddress);
    }

    let mut flags = PRESENT | USER;
    if writable {
        flags |= WRITABLE;
    }
    if !executable {
        if !nx_enabled() {
            return Err(PagingError::InvalidAddress);
        }
        flags |= NO_EXECUTE;
    }
    let mut created = [(0u64, 0usize, 0u64); 3];
    let mut count = 0;
    // SAFETY: this private process root is owned by the caller. Allocation
    // records every new parent edge so failure can revoke it before freeing.
    let result = unsafe {
        (|| {
            let mut current = space.root;
            for shift in [39, 30, 21] {
                let slot = index(virtual_address, shift);
                let empty = read_entry(current, slot) & PRESENT == 0;
                let child = ensure_user_table(current, slot, space.owner)?;
                if empty {
                    created[count] = (current, slot, child);
                    count += 1;
                }
                current = child;
            }
            let slot = index(virtual_address, 12);
            if read_entry(current, slot) & PRESENT != 0 {
                return Err(PagingError::AddressInUse);
            }
            // Seal the only kernel alias before publishing user authority.
            // After this point all admission checks have passed under one
            // critical section; pin publication cannot recoverably fail.
            set_user_alias_writable(physical_address, writable)?;
            if shared.is_none() {
                assert!(memory::pin_mapping(grant, space.owner, virtual_address));
            }
            write_entry(current, slot, physical_address | flags);
            Ok(())
        })()
    };
    if result.is_err() {
        for &(parent, slot, child) in created[..count].iter().rev() {
            // SAFETY: children are unpublished in reverse order, while each
            // parent still exists. No failed transaction published a leaf.
            unsafe {
                write_entry(parent, slot, 0);
            }
            assert!(
                // SAFETY: rollback removed this new parent edge; the unpublished
                // child is exclusively owned by this mapping transaction.
                unsafe { release_owned_table(space.owner, child) },
                "user-table rollback lost ownership"
            );
        }
    } else {
        // SAFETY: invalidate only the mapping just published by this caller.
        unsafe {
            asm!("invlpg [{page}]", page = in(reg) virtual_address, options(nostack, preserves_flags));
        }
    }
    result
}

use kernel::page_table::{tighten, ProtectionError};

impl From<ProtectionError> for PagingError {
    fn from(error: ProtectionError) -> Self {
        match error {
            ProtectionError::MissingMapping => Self::MissingMapping,
            ProtectionError::OutOfMemory => Self::OutOfMemory,
            ProtectionError::InvalidAddress => Self::InvalidAddress,
        }
    }
}

fn edit_supervisor(
    edit: impl FnOnce(&mut PhysicalTables, u64) -> Result<(), ProtectionError>,
) -> Result<(), PagingError> {
    let root = CPU_PAGING
        .bootstrap_root()
        .ok_or(PagingError::InvalidAddress)?;
    if crate::arch::interrupts_enabled() || read_cr3() != root || !nx_enabled() {
        return Err(PagingError::InvalidAddress);
    }
    // SAFETY: IF clear, no other CPU or published process root. The BSP owns
    // all cloned tables, and edits only tighten identity leaves. With PGE and
    // PCIDE off, CR3 reload retires all old walks before their tables are freed.
    memory::table_transaction(|| unsafe {
        kernel::page_table::edit_supervisor(&mut PhysicalTables, root, edit, || {
            write_cr3(root);
            assert_eq!(read_cr3(), root);
        })
        .map_err(PagingError::from)
    })
}

pub fn protect_kernel_page(
    address: u64,
    writable: bool,
    executable: bool,
) -> Result<(), PagingError> {
    edit_supervisor(|memory, root| {
        // SAFETY: edit_supervisor owns this private identity tree until commit.
        unsafe { tighten(memory, root, address, writable, executable) }
    })
}

/// Remove an already split, supervisor-only identity leaf without releasing
/// its reserved backing storage. All process roots inherit these guard holes.
///
/// # Safety
/// BSP bootstrap, with IF clear and the protected kernel root active, must own
/// this dedicated guard page in the reserved kernel data image. It must contain
/// no live object, current stack bytes, page table or device storage. No process
/// root may have been published. Failure is boot-fatal; no guard is remapped.
pub unsafe fn guard_kernel_page(address: u64) -> Result<(), PagingError> {
    unsafe extern "C" {
        static __kernel_data_start: u8;
        static __kernel_data_end: u8;
    }
    let root = CPU_PAGING
        .bootstrap_root()
        .ok_or(PagingError::InvalidAddress)?;
    let data_start = core::ptr::addr_of!(__kernel_data_start) as u64;
    let data_end = core::ptr::addr_of!(__kernel_data_end) as u64;
    if crate::arch::interrupts_enabled()
        || !address.is_multiple_of(PAGE_SIZE)
        || !(data_start..data_end).contains(&address)
    {
        return Err(PagingError::InvalidAddress);
    }
    let mut current = root;
    for shift in [39, 30, 21] {
        let entry = read_entry(current, index(address, shift));
        // protect_kernel_image has already split every data page. This helper
        // neither allocates tables nor changes neighboring mappings.
        if entry & PRESENT == 0 || entry & (USER | HUGE_OR_PAT) != 0 {
            return Err(PagingError::MissingMapping);
        }
        current = entry & TABLE_ADDRESS_MASK;
    }
    let slot = index(address, 12);
    let entry = read_entry(current, slot);
    if entry & PRESENT == 0
        || entry & USER != 0
        || entry & TABLE_ADDRESS_MASK != address
        || entry & NO_EXECUTE == 0
    {
        return Err(PagingError::InvalidAddress);
    }
    write_entry(current, slot, 0);
    // SAFETY: the caller's bootstrap ownership has retired this dedicated
    // guard mapping; invalidate the BSP's old translation before verification.
    asm!("invlpg [{}]", in(reg) address, options(nostack, preserves_flags));
    if translate_root(root, address).is_some() {
        return Err(PagingError::InvalidAddress);
    }
    Ok(())
}

pub fn protect_kernel_image() -> Result<(), PagingError> {
    unsafe extern "C" {
        static __kernel_text_start: u8;
        static __kernel_text_end: u8;
        static __kernel_rodata_start: u8;
        static __kernel_rodata_end: u8;
        static __kernel_data_start: u8;
        static __kernel_data_end: u8;
    }
    #[cfg(feature = "memory-test-faults")]
    {
        let baseline = memory::snapshot();
        let root = read_cr3();
        let address = core::ptr::addr_of!(__kernel_text_start) as u64;
        let result = edit_supervisor(|memory, stage| {
            // SAFETY: the stage is private. Reject the next W+X request after
            // editing a real kernel leaf, without installing either permission.
            unsafe {
                tighten(memory, stage, address, false, true)?;
                tighten(memory, stage, address + PAGE_SIZE, true, true)
            }
        });
        assert_eq!(result, Err(PagingError::InvalidAddress));
        assert_eq!(read_cr3(), root);
        assert_eq!(memory::snapshot(), baseline);
        crate::serial::println("PERMISSION_ROLLBACK_READY root=unchanged reclaimed=true");
    }
    edit_supervisor(|memory, root| {
        for (start, end, writable, executable) in [
            (
                core::ptr::addr_of!(__kernel_text_start) as u64,
                core::ptr::addr_of!(__kernel_text_end) as u64,
                false,
                true,
            ),
            (
                core::ptr::addr_of!(__kernel_rodata_start) as u64,
                core::ptr::addr_of!(__kernel_rodata_end) as u64,
                false,
                false,
            ),
            (
                core::ptr::addr_of!(__kernel_data_start) as u64,
                core::ptr::addr_of!(__kernel_data_end) as u64,
                true,
                false,
            ),
        ] {
            if start >= end || end & (PAGE_SIZE - 1) != 0 {
                return Err(ProtectionError::InvalidAddress);
            }
            for address in (start..end).step_by(PAGE_SIZE as usize) {
                // SAFETY: only the unpublished image clone is edited.
                unsafe { tighten(memory, root, address, writable, executable)? };
            }
        }
        Ok(())
    })?;
    crate::serial::println("KERNEL_IMAGE_PROTECTED text=rx rodata=r data=rw-nx");
    Ok(())
}

/// Finish the bootstrap-only supervisor map. Thereafter no public API may
/// change reserved/firmware/kernel permissions or create another physical alias.
/// All allocator RAM has a 4-KiB NX identity leaf; every other retained leaf is
/// NX except the read-only linked kernel text. User RO/RX publication can then
/// tighten its one supervisor alias without allocating or changing neighbors.
pub fn seal_kernel_mappings(boot_info: &genos_abi::BootInfo) -> Result<(), PagingError> {
    if crate::arch::interrupts_enabled() || CPU_PAGING.bootstrap_root().is_none() {
        return Err(PagingError::InvalidAddress);
    }
    let regions = genos_abi::boot_memory::validate_map(&boot_info.memory_map)
        .map_err(|_| PagingError::InvalidAddress)?;
    edit_supervisor(|memory, root| {
        for region in regions {
            if region.kind != genos_abi::MemoryRegionKind::Usable {
                continue;
            }
            let mut address = (region.start.max(PAGE_SIZE) + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
            let end = (region.start + region.size) & !(PAGE_SIZE - 1);
            while address < end {
                // SAFETY: only the unpublished sealing clone is edited.
                unsafe { tighten(memory, root, address, true, false)? };
                address = (address | ((1 << 21) - 1)) + 1;
            }
        }
        unsafe extern "C" {
            static __kernel_text_start: u8;
            static __kernel_text_end: u8;
        }
        let text_start = core::ptr::addr_of!(__kernel_text_start) as u64;
        let text_end = core::ptr::addr_of!(__kernel_text_end) as u64;
        // SAFETY: BSP owns the fully cloned identity-only supervisor tree before
        // process publication. Restriction is global across its future shared roots.
        unsafe fn seal_table(physical: u64, level: u8, text_start: u64, text_end: u64) -> bool {
            for slot in 0..ENTRY_COUNT {
                let entry = read_entry(physical, slot);
                if entry & PRESENT == 0 {
                    continue;
                }
                if level == 1 || entry & HUGE_OR_PAT != 0 {
                    let shift = 12 + 9 * (level - 1);
                    let frame = entry & TABLE_ADDRESS_MASK & !((1u64 << shift) - 1);
                    let end = frame + (1u64 << shift);
                    if frame < text_end && text_start < end {
                        if level != 1
                            || frame < text_start
                            || end > text_end
                            || entry & WRITABLE != 0
                        {
                            return false;
                        }
                    } else {
                        write_entry(physical, slot, entry | NO_EXECUTE);
                    }
                } else if !seal_table(entry & TABLE_ADDRESS_MASK, level - 1, text_start, text_end) {
                    return false;
                }
            }
            true
        }
        // SAFETY: all writes target private tables until the whole walk succeeds.
        if !unsafe { seal_table(root, 4, text_start, text_end) } {
            return Err(ProtectionError::InvalidAddress);
        }
        Ok(())
    })?;
    CPU_PAGING
        .seal_kernel(read_cr3())
        .expect("sealed hardware root mismatch");
    crate::serial::println("PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx");
    Ok(())
}

/// Caller holds the BSP critical section and either has not yet published the
/// user leaf or has unlinked it from an inactive, retired address space.
fn set_user_alias_writable(frame: u64, writable: bool) -> Result<(), PagingError> {
    // SAFETY: all managed RAM was split and sealed before user construction;
    // shared supervisor tables remain live for the entire kernel lifetime.
    unsafe {
        if crate::arch::interrupts_enabled() {
            return Err(PagingError::InvalidAddress);
        }
        let mut current = CPU_PAGING
            .sealed_root()
            .ok_or(PagingError::InvalidAddress)?;
        for shift in [39, 30, 21] {
            let entry = read_entry(current, index(frame, shift));
            if entry & PRESENT == 0 || entry & (USER | HUGE_OR_PAT) != 0 {
                return Err(PagingError::InvalidAddress);
            }
            current = entry & TABLE_ADDRESS_MASK;
        }
        let slot = index(frame, 12);
        let mut entry = read_entry(current, slot);
        if entry & PRESENT == 0
            || entry & USER != 0
            || entry & NO_EXECUTE == 0
            || entry & TABLE_ADDRESS_MASK != frame
        {
            return Err(PagingError::InvalidAddress);
        }
        if writable {
            entry |= WRITABLE;
        } else {
            entry &= !WRITABLE;
        }
        write_entry(current, slot, entry);
        asm!("invlpg [{}]", in(reg) frame, options(nostack, preserves_flags));
    }
    Ok(())
}

pub fn activate(space: AddressSpace) {
    crate::arch::without_interrupts(|| {
        assert!(
            memory::is_live(space.authority),
            "stale address-space activation"
        );
        CPU_PAGING
            .admit_switch(space.root)
            .expect("CPU root switch admission");
        // SAFETY: the admitted BSP holds the live root authority; local IRQs
        // remain masked through CR3 reload, exact readback and publication.
        unsafe {
            write_cr3(space.root);
        }
        publish_active_root(space.root);
    });
}

pub fn activate_kernel() {
    crate::arch::without_interrupts(|| {
        if let Some(root) = CPU_PAGING.kernel_root() {
            CPU_PAGING
                .admit_switch(root)
                .expect("kernel root switch admission");
            // SAFETY: kernel root outlives the machine. This CR3 reload retires
            // every previous private translation before teardown is admitted.
            unsafe {
                write_cr3(root);
            }
            publish_active_root(root);
        }
    });
}

fn publish_active_root(target: u64) {
    assert!(
        !crate::arch::interrupts_enabled(),
        "CPU root publication requires IF clear"
    );
    let observed = read_cr3();
    if let Err(error) = CPU_PAGING.record_switch(target, observed) {
        crate::serial::print("CPU_LOCAL_ROOT_REJECTED reason=");
        crate::serial::print(match error {
            kernel::cpu_paging::Error::HardwareMismatch => "hardware-mismatch",
            kernel::cpu_paging::Error::InvalidRoot => "invalid-root",
            kernel::cpu_paging::Error::WrongPhase => "wrong-phase",
            kernel::cpu_paging::Error::AlreadyInitialized => "already-initialized",
        });
        crate::serial::println(" policy=halt");
        // Hardware already changed. Do not publish a guessed root, restore IF,
        // dispatch another context, reclaim any frame or attempt a rollback.
        crate::arch::halt_loop();
    }
}

pub fn owns_user_entry(space: AddressSpace) -> bool {
    kernel::exception::owns_user_entry(space.root, active_root(), read_cr3())
}

pub fn active_root() -> u64 {
    CPU_PAGING.active_root().unwrap_or(0)
}

/// Retain the BSP supervisor identity mapping for a bounded device capability.
pub fn admits_device_region(base: u64, length: u32) -> bool {
    let Some(root) = CPU_PAGING.sealed_root() else {
        return false;
    };
    // SAFETY: BSP owns the initialized active hierarchy, IRQs cannot mutate
    // topology during this boot admission, and the mappings remain permanent.
    unsafe { kernel::virtio_pci::identity_span(&PhysicalTables, root, base, length) }
}

pub fn benchmark_address_space_switch(
    space: AddressSpace,
    samples: u32,
) -> Option<AddressSpaceSwitchBenchmark> {
    if samples == 0 || CPU_PAGING.sealed_root().is_none() {
        return None;
    }

    let interrupts_were_enabled = crate::arch::interrupts_enabled();
    crate::arch::disable_interrupts();
    activate_kernel();

    let mut total_cycles = 0u64;
    let mut min_pair_cycles = u64::MAX;
    for _ in 0..samples {
        let started = crate::arch::timestamp_cycles();
        activate(space);
        activate_kernel();
        let elapsed = crate::arch::timestamp_cycles().saturating_sub(started);
        total_cycles = total_cycles.saturating_add(elapsed);
        min_pair_cycles = min_pair_cycles.min(elapsed);
    }

    if interrupts_were_enabled {
        crate::arch::enable_interrupts();
    }

    Some(AddressSpaceSwitchBenchmark {
        samples,
        min_pair_cycles,
        average_pair_cycles: total_cycles / u64::from(samples),
    })
}

pub fn translate(space: AddressSpace, virtual_address: u64) -> Option<u64> {
    if !memory::is_live(space.authority) {
        return None;
    }
    translate_root(space.root, virtual_address)
}

/// Resolve only the exact owner's pinned 4-KiB user leaf, including effective
/// ancestor permissions. Never return a supervisor/huge/foreign mapping as user
/// memory. Called only with local IRQs masked for the complete copy lifetime.
fn user_page(space: AddressSpace, address: u64, write: bool) -> Option<u64> {
    let (_, _, entry) = user_leaf(space, address)?;
    if write && entry & WRITABLE == 0 {
        return None;
    }
    let physical = entry & TABLE_ADDRESS_MASK;
    let owned = memory::mapping_matches(space.owner, physical, address);
    let shared = entry & (WRITABLE | NO_EXECUTE) == NO_EXECUTE
        && memory::shared_mapping_at(space.owner, physical, address).is_some();
    (owned || shared).then_some(physical)
}

/// Resolve copied leaf metadata only; the IRQ-masked caller holds the complete
/// lifetime. Tables must belong to this exact live root owner, including imports.
fn user_leaf(space: AddressSpace, address: u64) -> Option<(u64, usize, u64)> {
    if !memory::is_live(space.authority)
        || !address.is_multiple_of(PAGE_SIZE)
        || !(USER_BASE..USER_BASE + (1 << 39)).contains(&address)
    {
        return None;
    }
    // SAFETY: each private table grant is checked before access. The BSP masks
    // IRQs throughout the caller's operation; no table/reference can escape.
    // User ancestors must retain writable traversal (leaf authority still wins).
    unsafe {
        let mut current = space.root;
        for shift in [39, 30, 21, 12] {
            memory::find_grant(space.owner, current, Kind::Table)?;
            let slot = index(address, shift);
            let entry = read_entry(current, slot);
            if entry & (PRESENT | USER) != PRESENT | USER
                || (shift != 12
                    && (entry & HUGE_OR_PAT != 0
                        || entry & WRITABLE == 0
                        || entry & NO_EXECUTE != 0))
            {
                return None;
            }
            if shift == 12 {
                return Some((current, slot, entry));
            }
            current = entry & TABLE_ADDRESS_MASK;
        }
        None
    }
}

pub fn valid_user_range(space: AddressSpace, address: u64, length: usize, write: bool) -> bool {
    crate::arch::without_interrupts(|| {
        memory::is_live(space.authority)
            && kernel::user_copy::Plan::new(address, length)
                .and_then(|plan| plan.resolve(|page| user_page(space, page, write)))
                .is_some()
    })
}

pub fn copy_from_user(space: AddressSpace, address: u64, output: &mut [u8]) -> bool {
    crate::arch::without_interrupts(|| {
        let Some(plan) = kernel::user_copy::Plan::new(address, output.len()) else {
            return false;
        };
        if !memory::is_live(space.authority) {
            return false;
        }
        let Some(physical) = plan.resolve(|page| user_page(space, page, false)) else {
            return false;
        };
        let mut offset = 0;
        for (chunk, physical) in plan.chunks().iter().zip(physical) {
            for (index, byte) in output[offset..offset + chunk.length].iter_mut().enumerate() {
                // SAFETY: the complete plan was validated under the same BSP
                // critical section. This supervisor alias belongs to a live,
                // pinned user grant; no teardown, remap or user runs until exit.
                *byte = unsafe { core::ptr::read_volatile((physical + index as u64) as *const u8) };
            }
            offset += chunk.length;
        }
        true
    })
}

pub fn copy_to_user(space: AddressSpace, address: u64, input: &[u8]) -> bool {
    crate::arch::without_interrupts(|| {
        let Some(plan) = kernel::user_copy::Plan::new(address, input.len()) else {
            return false;
        };
        if !memory::is_live(space.authority) {
            return false;
        }
        let Some(physical) = plan.resolve(|page| user_page(space, page, true)) else {
            return false;
        };
        let mut offset = 0;
        for (chunk, physical) in plan.chunks().iter().zip(physical) {
            for (index, &byte) in input[offset..offset + chunk.length].iter().enumerate() {
                // SAFETY: every destination page and its effective writable
                // authority was checked before the first write. The entire
                // copy holds the BSP critical section; no raw user borrow lives.
                unsafe { core::ptr::write_volatile((physical + index as u64) as *mut u8, byte) };
            }
            offset += chunk.length;
        }
        true
    })
}

fn translate_root(root: u64, virtual_address: u64) -> Option<u64> {
    unsafe {
        let pml4e = read_entry(root, index(virtual_address, 39));
        if pml4e & PRESENT == 0 {
            return None;
        }
        let pdpte = read_entry(pml4e & TABLE_ADDRESS_MASK, index(virtual_address, 30));
        if pdpte & PRESENT == 0 {
            return None;
        }
        if pdpte & HUGE_OR_PAT != 0 {
            return Some((pdpte & PAGE_1G_ADDRESS_MASK) + (virtual_address & ((1 << 30) - 1)));
        }
        let pde = read_entry(pdpte & TABLE_ADDRESS_MASK, index(virtual_address, 21));
        if pde & PRESENT == 0 {
            return None;
        }
        if pde & HUGE_OR_PAT != 0 {
            return Some((pde & PAGE_2M_ADDRESS_MASK) + (virtual_address & ((1 << 21) - 1)));
        }
        let pte = read_entry(pde & TABLE_ADDRESS_MASK, index(virtual_address, 12));
        if pte & PRESENT == 0 {
            return None;
        }
        Some((pte & TABLE_ADDRESS_MASK) + (virtual_address & (PAGE_SIZE - 1)))
    }
}

pub fn allocate_zeroed_frame(space: AddressSpace) -> Result<Grant, PagingError> {
    if !memory::is_live(space.authority) {
        return Err(PagingError::InvalidAddress);
    }
    memory::alloc_frame(space.owner, Kind::User).ok_or(PagingError::OutOfMemory)
}

/// Adapter for the heap transaction, used only after returning to the kernel
/// root. The arena shares the already constructed image's first leaf table;
/// heap operations never allocate or retain additional page-table frames.
pub struct UserHeapBackend(pub AddressSpace);

impl kernel::user_heap::Backend for UserHeapBackend {
    fn map_page(&mut self, address: u64) -> Result<(), ()> {
        crate::arch::without_interrupts(|| {
            if active_root() == self.0.root
                || user_page(self.0, USER_DATA, true).is_none()
                || !heap_page_address(address)
            {
                return Err(());
            }
            let frame = allocate_zeroed_frame(self.0).map_err(|_| ())?;
            if map_user_page_inner(self.0, address, frame, true, false).is_err() {
                // SAFETY: failed publication leaves this newly zeroed grant
                // exclusively owned and unpinned. IRQs exclude scheduling and
                // teardown throughout allocation, rollback and release.
                assert!(unsafe { memory::free_frame(frame) });
                return Err(());
            }
            Ok(())
        })
    }

    fn unmap_page(&mut self, address: u64) {
        unmap_heap_page(self.0, address).expect("heap ledger and private mapping disagree");
    }
}

fn heap_page_address(address: u64) -> bool {
    address.is_multiple_of(PAGE_SIZE)
        && (kernel::user_heap::BASE
            ..kernel::user_heap::BASE + genos_abi::USER_HEAP_PAGE_CAPACITY * PAGE_SIZE)
            .contains(&address)
}

fn unmap_heap_page(space: AddressSpace, address: u64) -> Result<(), PagingError> {
    crate::arch::without_interrupts(|| {
        if active_root() == space.root {
            return Err(PagingError::ActiveAddressSpace);
        }
        if !heap_page_address(address) {
            return Err(PagingError::InvalidAddress);
        }
        let physical = user_page(space, address, true).ok_or(PagingError::MissingMapping)?;
        // SAFETY: user_page checked every owned table and the exact pinned
        // leaf. This root is inactive after CR3 retirement on the admitted BSP,
        // with PCID/PGE disabled. IRQ exclusion prevents user execution or any
        // competing mutation until the leaf is unlinked, unpinned and scrubbed.
        // The fixed heap arena leaves its shared image/stack tables alive.
        unsafe {
            let mut current = space.root;
            for shift in [39, 30, 21] {
                current = read_entry(current, index(address, shift)) & TABLE_ADDRESS_MASK;
            }
            write_entry(current, index(address, 12), 0);
            set_user_alias_writable(physical, true).expect("owned heap supervisor alias");
            let grant = memory::retire_mapping(space.owner, physical, address)
                .expect("validated heap mapping pin");
            assert!(memory::free_frame(grant), "validated heap ownership");
        }
        Ok(())
    })
}

pub fn destroy_user_address_space(space: AddressSpace) -> Result<u64, PagingError> {
    #[cfg(not(feature = "performance-metrics"))]
    use crate::arch::without_interrupts as retire;
    #[cfg(feature = "performance-metrics")]
    use crate::performance::masked_retirement as retire;

    retire(|| {
        if !memory::is_live(space.authority) {
            return Err(PagingError::InvalidAddress);
        }
        if active_root() == space.root {
            return Err(PagingError::ActiveAddressSpace);
        }
        let exports = memory::shared_mappings_from(space.owner);
        for token in exports.iter().flatten() {
            let borrower = shared_borrower(*token);
            if active_root() == borrower.root {
                return Err(PagingError::ActiveAddressSpace);
            }
            if user_page(borrower, token.virtual_address(), false) != Some(token.address()) {
                return Err(PagingError::InvalidAddress);
            }
        }
        // SAFETY: the live root token identifies this private owner. This BSP
        // has switched away (CR3 flushes nonglobal user translations; PCID is
        // not enabled). Validate the complete tree before any mutation, then
        // unlink each edge before scrubbing/releasing its backing grant.
        unsafe {
            let entry = read_entry(space.root, USER_PML4_INDEX);
            let mut released = 0;
            let mut tables = kernel::page_table::PrivateTables::rooted(space.root);
            if entry & PRESENT != 0 {
                if entry & HUGE_OR_PAT != 0 || entry & USER == 0 {
                    return Err(PagingError::InvalidAddress);
                }
                let tree_frames = validate_user_table(
                    space.owner,
                    entry & TABLE_ADDRESS_MASK,
                    3,
                    USER_BASE,
                    &mut tables,
                )?;
                if memory::owner_frames(space.owner) != tree_frames + 1 {
                    return Err(PagingError::InvalidAddress);
                }
            } else if memory::owner_frames(space.owner) != 1 {
                return Err(PagingError::InvalidAddress);
            }
            if tables.imports != memory::owner_imports(space.owner)
                || memory::borrowed_buffers(space.owner) != 0
            {
                return Err(PagingError::InvalidAddress);
            }
            // All source tables and every exported root/leaf have passed. No
            // recoverable failure follows the first unlink. CR3 switch-away
            // retired each inactive root's translations (PCID/PGE disabled).
            for token in exports.into_iter().flatten() {
                let borrower = shared_borrower(token);
                let (table, slot, _) = user_leaf(borrower, token.virtual_address())
                    .expect("validated shared borrower");
                write_entry(table, slot, 0);
                assert!(
                    memory::cancel_shared_mapping(token),
                    "validated exported mapping"
                );
            }
            if entry & PRESENT != 0 {
                let user_root = entry & TABLE_ADDRESS_MASK;
                write_entry(space.root, USER_PML4_INDEX, 0);
                released += release_user_table(space.owner, user_root, 3, USER_BASE);
                assert!(
                    release_owned_table(space.owner, user_root),
                    "validated user root ownership"
                );
                released += 1;
            }
            assert!(
                memory::free_frame(space.authority),
                "validated address-space ownership"
            );
            assert_eq!(
                memory::owner_frames(space.owner),
                0,
                "unpublished user grant leaked"
            );
            Ok(released + 1)
        }
    })
}

fn shared_borrower(token: SharedMapping) -> AddressSpace {
    AddressSpace {
        root: token.borrower_root().address(),
        authority: token.borrower_root(),
        owner: token.owner(),
    }
}

struct PhysicalTables;
// SAFETY: the BSP owns cloned tables exclusively; callers validate source
// roots. Frames are identity-mapped, zeroed before publication, and allocated
// by the ownership bitmap. No leaf frame is released by this adapter.
unsafe impl kernel::page_table::TableMemory for PhysicalTables {
    fn allocate(&mut self) -> Option<u64> {
        unsafe { allocate_table().ok() }
    }
    unsafe fn read(&self, root: u64, slot: usize) -> u64 {
        read_entry(root, slot)
    }
    unsafe fn write(&mut self, root: u64, slot: usize, entry: u64) {
        write_entry(root, slot, entry);
    }
    fn release(&mut self, frame: u64) {
        assert!(
            // SAFETY: only detached and translation-retired tables reach release.
            unsafe { release_owned_table(Owner::KERNEL, frame) },
            "page-table rollback lost ownership"
        );
    }
}

unsafe fn clone_table(source_phys: u64, level: u8) -> Result<u64, PagingError> {
    kernel::page_table::clone_supervisor(&mut PhysicalTables, source_phys, level)
        .ok_or(PagingError::OutOfMemory)
}

unsafe fn ensure_user_table(parent: u64, slot: usize, owner: Owner) -> Result<u64, PagingError> {
    let mut entry = read_entry(parent, slot);
    if entry & PRESENT == 0 {
        let table_phys = memory::alloc_frame(owner, Kind::Table)
            .ok_or(PagingError::OutOfMemory)?
            .address();
        entry = table_phys | PRESENT | WRITABLE | USER;
        write_entry(parent, slot, entry);
    } else if entry & HUGE_OR_PAT != 0
        || entry & USER == 0
        || entry & WRITABLE == 0
        || entry & NO_EXECUTE != 0
    {
        return Err(PagingError::AddressInUse);
    }
    let child = entry & TABLE_ADDRESS_MASK;
    if memory::find_grant(owner, child, Kind::Table).is_none() {
        return Err(PagingError::InvalidAddress);
    }
    Ok(child)
}

unsafe fn allocate_table() -> Result<u64, PagingError> {
    memory::alloc_frame(Owner::KERNEL, Kind::Table)
        .map(Grant::address)
        .ok_or(PagingError::OutOfMemory)
}

/// Caller owns the table identity and has removed every published parent edge.
unsafe fn release_owned_table(owner: Owner, frame: u64) -> bool {
    let Some(grant) = memory::find_grant(owner, frame, Kind::Table) else {
        return false;
    };
    memory::free_frame(grant)
}

unsafe fn validate_user_table(
    owner: Owner,
    physical: u64,
    level: u8,
    base: u64,
    tables: &mut kernel::page_table::PrivateTables,
) -> Result<usize, PagingError> {
    if !tables.visit(physical) || memory::find_grant(owner, physical, Kind::Table).is_none() {
        return Err(PagingError::InvalidAddress);
    }
    let mut frames = 1;
    for slot in 0..ENTRY_COUNT {
        // The caller admitted an inactive private root after CR3 retirement;
        // hardware cannot update A/D bits in this exclusively owned user tree.
        let entry = kernel::page_table::read_inactive_entry(physical as *const u64, slot);
        if entry & PRESENT == 0 {
            continue;
        }
        if entry & USER == 0 || (level > 1 && entry & HUGE_OR_PAT != 0) {
            return Err(PagingError::InvalidAddress);
        }
        let frame = entry & TABLE_ADDRESS_MASK;
        let address = base + ((slot as u64) << (12 + 9 * (level - 1)));
        if level == 1 {
            if memory::mapping_matches(owner, frame, address) {
                frames += 1;
            } else if entry & (WRITABLE | NO_EXECUTE) != NO_EXECUTE
                || memory::shared_mapping_at(owner, frame, address).is_none()
            {
                return Err(PagingError::InvalidAddress);
            } else {
                tables.imports += 1;
            }
        } else {
            frames += validate_user_table(owner, frame, level - 1, address, tables)?;
        }
    }
    Ok(frames)
}

unsafe fn release_user_table(owner: Owner, physical: u64, level: u8, base: u64) -> u64 {
    let mut released = 0;
    for slot in 0..ENTRY_COUNT {
        // As for validation: the private tree remains inactive and exclusively
        // owned until all edges/pins have been retired and its frames released.
        let entry = kernel::page_table::read_inactive_entry(physical as *const u64, slot);
        if entry & PRESENT == 0 {
            continue;
        }
        let frame = entry & TABLE_ADDRESS_MASK;
        let address = base + ((slot as u64) << (12 + 9 * (level - 1)));
        write_entry(physical, slot, 0);
        if level == 1 {
            if let Some(token) = memory::shared_mapping_at(owner, frame, address) {
                // Only this borrower's edge retires; the source alias stays RO
                // and its allocation remains pinned by its primary mapping.
                assert!(
                    memory::cancel_shared_mapping(token),
                    "validated imported mapping"
                );
                continue;
            }
            // The owning root is inactive and its prior CR3 was retired. No
            // executable/read-only user translation survives this unlink.
            // Restore write access only now, so scrub/reuse cannot defeat it.
            set_user_alias_writable(frame, true).expect("validated supervisor alias");
            let grant =
                memory::retire_mapping(owner, frame, address).expect("validated mapping pin");
            assert!(memory::free_frame(grant), "validated leaf ownership");
        } else {
            released += release_user_table(owner, frame, level - 1, address);
            assert!(
                release_owned_table(owner, frame),
                "validated table ownership"
            );
        }
        released += 1;
    }
    released
}

/// Caller validates live identity-mapped table storage and holds the BSP's
/// topology authority. Hardware may update A/D flags even with interrupts off;
/// return a copied entry rather than any reference to the table allocation.
#[inline(always)]
unsafe fn read_entry(physical: u64, slot: usize) -> u64 {
    kernel::page_table::read_entry(physical as *const u64, slot)
}

/// As above, with entry mutation authority. Publication, invalidation and
/// unlink-before-release remain the caller's ordering obligations.
#[inline(always)]
unsafe fn write_entry(physical: u64, slot: usize, entry: u64) {
    kernel::page_table::write_entry(physical as *mut u64, slot, entry);
}

unsafe fn write_cr3(root: u64) {
    asm!("mov cr3, {root}", root = in(reg) root, options(nostack, preserves_flags));
}

fn read_cr3() -> u64 {
    let value: u64;
    unsafe { asm!("mov {}, cr3", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}

fn nx_enabled() -> bool {
    let low: u32;
    let high: u32;
    unsafe {
        asm!(
            "rdmsr",
            in("ecx") 0xc000_0080u32,
            out("eax") low,
            out("edx") high,
            options(nomem, nostack, preserves_flags),
        )
    };
    ((u64::from(high) << 32) | u64::from(low)) & (1 << 11) != 0
}

const fn index(address: u64, shift: u8) -> usize {
    ((address >> shift) & 0x1ff) as usize
}

/// Exercise the production allocator and mapper, including denial before any
/// scrubbing, stale root reuse, active-root refusal and exact owner cleanup.
#[cfg(feature = "memory-test-faults")]
pub fn run_ownership_probe() -> bool {
    crate::arch::without_interrupts(|| {
        let baseline = memory::allocated_frames();
        let Ok(first) = create_user_address_space() else {
            return false;
        };
        let Ok(other) = create_user_address_space() else {
            return false;
        };
        let Ok(grant) = allocate_zeroed_frame(first) else {
            return false;
        };
        let frame = grant.address();
        // SAFETY: this unpublished grant is owned solely by the probe; its
        // identity map spans exactly one page, with local IRQs masked.
        unsafe {
            core::ptr::write_bytes(frame as *mut u8, 0xa5, PAGE_SIZE as usize);
        }
        let before_denial = memory::allocated_frames();
        let pending_denied =
            destroy_user_address_space(first).is_err() && memory::is_live(first.authority);
        let foreign = map_user_page(other, USER_DATA, grant, true, false).is_err();
        let noncanonical = map_user_page(first, USER_DATA | (1 << 63), grant, true, false).is_err();
        if !pending_denied
            || !foreign
            || !noncanonical
            || memory::allocated_frames() != before_denial
        {
            return false;
        }
        if map_user_page(first, USER_DATA, grant, true, false).is_err() {
            return false;
        }
        // SAFETY: exclusive inactive probe tree. Install two edges to an
        // empty table and one balancing unreachable grant. Restore both edges
        // before releasing either temporary grant. Neither root was activated.
        unsafe {
            let pdpt = read_entry(first.root, USER_PML4_INDEX) & TABLE_ADDRESS_MASK;
            let Some(empty) = memory::alloc_frame(first.owner, Kind::Table) else {
                return false;
            };
            let Some(spare) = memory::alloc_frame(first.owner, Kind::Table) else {
                return false;
            };
            let edge = empty.address() | PRESENT | WRITABLE | USER;
            for slot in [510, 511] {
                assert_eq!(read_entry(pdpt, slot), 0);
                write_entry(pdpt, slot, edge);
            }
            let live = memory::allocated_frames();
            assert_eq!(
                destroy_user_address_space(first),
                Err(PagingError::InvalidAddress)
            );
            assert_eq!(live, memory::allocated_frames());
            for slot in [510, 511] {
                assert_eq!(read_entry(pdpt, slot), edge);
                write_entry(pdpt, slot, 0);
            }
            assert!(memory::free_frame(empty) && memory::free_frame(spare));
        }
        let before_alias = memory::allocated_frames();
        let alias = map_user_page(first, USER_DATA + PAGE_SIZE, grant, true, false).is_err();
        // SAFETY: deliberately retrying a pinned token must fail before touching
        // memory. The page remains mapped; no successful release is permitted.
        let pinned = unsafe { !memory::free_frame(grant) };
        // SAFETY: the validated identity grant is still live and held by this
        // probe. Volatile reads verify a denied release did not erase its bytes.
        let intact = unsafe {
            (0..PAGE_SIZE)
                .all(|offset| core::ptr::read_volatile((frame + offset) as *const u8) == 0xa5)
        };
        let mappings =
            translate(first, USER_DATA) == Some(frame) && translate(other, USER_DATA).is_none();
        activate(first);
        let active_map_denied = map_user_page(first, USER_DATA + PAGE_SIZE, grant, true, false)
            == Err(PagingError::ActiveAddressSpace);
        let active_denied =
            destroy_user_address_space(first) == Err(PagingError::ActiveAddressSpace);
        activate_kernel();
        if !alias
            || !pinned
            || !intact
            || !mappings
            || !active_denied
            || !active_map_denied
            || memory::allocated_frames() != before_alias
        {
            return false;
        }
        if destroy_user_address_space(first).is_err() || destroy_user_address_space(other).is_err()
        {
            return false;
        }
        let Ok(reused) = create_user_address_space() else {
            return false;
        };
        let stale = allocate_zeroed_frame(first).is_err()
            && translate(first, USER_DATA).is_none()
            && destroy_user_address_space(first).is_err()
            // SAFETY: a retired generation cannot authorize access even when
            // the physical allocator has reused the root/leaf address.
            && unsafe { !memory::free_frame(grant) };
        if destroy_user_address_space(reused).is_err() {
            return false;
        }
        stale && memory::allocated_frames() == baseline && memory::snapshot().1
    })
}

/// Exercise imported leaves through the production allocator, mapper, copies,
/// CR3 switches and both teardown orders. Every OOM position is rolled back.
#[cfg(feature = "memory-test-faults")]
pub fn run_shared_mapping_probe() -> bool {
    use kernel::frame_grant::SHARED_MAPPING_CAPACITY;
    crate::arch::without_interrupts(|| {
        let baseline = memory::allocated_frames();
        let Ok(source) = create_user_address_space() else {
            return false;
        };
        let Ok(borrower) = create_user_address_space() else {
            return false;
        };
        let Ok(stranger) = create_user_address_space() else {
            return false;
        };
        let Ok(grant) = allocate_zeroed_frame(source) else {
            return false;
        };
        let frame = grant.address();
        // SAFETY: one unpublished live exclusive page. Poison before its RO
        // supervisor/user aliases are sealed. No reference survives publication.
        unsafe {
            core::ptr::write_bytes(frame as *mut u8, 0xa5, PAGE_SIZE as usize);
        }
        if map_user_page(source, USER_DATA, grant, false, false).is_err() {
            return false;
        }
        for (offset, writable, executable) in [(1, true, false), (2, false, true)] {
            let Ok(leaf) = allocate_zeroed_frame(source) else {
                return false;
            };
            if map_user_page(
                source,
                USER_DATA + offset * PAGE_SIZE,
                leaf,
                writable,
                executable,
            )
            .is_err()
                || map_shared_user_page(source, USER_DATA + offset * PAGE_SIZE, borrower, USER_DATA)
                    .is_ok()
            {
                return false;
            }
        }
        let Ok(private) = allocate_zeroed_frame(stranger) else {
            return false;
        };
        if map_user_page(stranger, USER_DATA, private, true, false).is_err()
            || !copy_to_user(stranger, USER_DATA, &[0x7e])
            || map_shared_user_page(source, USER_DATA, stranger, USER_DATA)
                != Err(PagingError::AddressInUse)
            || memory::shared_mappings_from(source.owner)
                .iter()
                .any(Option::is_some)
        {
            return false;
        }
        let constructed = memory::allocated_frames();
        // An empty borrower requires exactly three private table allocations.
        for cutoff in 0..3 {
            memory::fail_after(Some(cutoff));
            let result = map_shared_user_page(source, USER_DATA, borrower, USER_DATA);
            memory::fail_after(None);
            if result != Err(PagingError::OutOfMemory)
                || memory::allocated_frames() != constructed
                || translate(borrower, USER_DATA).is_some()
                || memory::shared_mappings_from(source.owner)
                    .iter()
                    .any(Option::is_some)
                || !memory::snapshot().1
            {
                return false;
            }
        }
        // Leave just three borrower quota charges. Reserving the import uses
        // one; the third table allocation then fails after two edges exist.
        // Canceling must return both those frames and the reserved import charge.
        let mut quota_grants = [None; kernel::frame_grant::USER_FRAME_LIMIT - 4];
        for slot in &mut quota_grants {
            let Ok(grant) = allocate_zeroed_frame(borrower) else {
                return false;
            };
            *slot = Some(grant);
        }
        let quota_baseline = memory::allocated_frames();
        if map_shared_user_page(source, USER_DATA, borrower, USER_DATA)
            != Err(PagingError::OutOfMemory)
            || memory::allocated_frames() != quota_baseline
            || translate(borrower, USER_DATA).is_some()
            || memory::shared_mappings_from(source.owner)
                .iter()
                .any(Option::is_some)
            || !memory::snapshot().1
        {
            return false;
        }
        for grant in quota_grants.into_iter().flatten() {
            // SAFETY: unpublished private quota fixtures have no aliases or
            // references. The failed mapping retired its independent tables.
            if !unsafe { memory::free_frame(grant) } {
                return false;
            }
        }
        if memory::allocated_frames() != constructed {
            return false;
        }
        if map_shared_user_page(source, USER_DATA, borrower, USER_DATA).is_err() {
            return false;
        }
        let shared_baseline = memory::allocated_frames();
        let mut byte = [0];
        if !copy_from_user(borrower, USER_DATA, &mut byte)
            || byte != [0xa5]
            || copy_to_user(borrower, USER_DATA, &[0x5a])
            || map_shared_user_page(source, USER_DATA, source, USER_DATA + 3 * PAGE_SIZE).is_ok()
            || map_shared_user_page(borrower, USER_DATA, stranger, USER_DATA).is_ok()
            || map_shared_user_page(source, USER_DATA, borrower, USER_DATA).is_ok()
            || revoke_shared_user_page(stranger, USER_DATA, borrower, USER_DATA).is_ok()
        {
            return false;
        }
        let old = memory::shared_mapping_at(borrower.owner, frame, USER_DATA).unwrap();
        activate(borrower);
        // SAFETY: this fixture's live read-only imported PTE, with local IRQs
        // masked. read_user_byte temporarily enables AC and restores flags.
        let cpu_read = unsafe { read_user_byte(USER_DATA) } == 0xa5;
        let active_denied = destroy_user_address_space(source)
            == Err(PagingError::ActiveAddressSpace)
            && revoke_shared_user_page(source, USER_DATA, borrower, USER_DATA)
                == Err(PagingError::ActiveAddressSpace);
        activate_kernel();
        activate(source);
        let source_active_denied =
            map_shared_user_page(source, USER_DATA, stranger, USER_DATA + PAGE_SIZE)
                == Err(PagingError::ActiveAddressSpace);
        activate_kernel();
        if !cpu_read || !source_active_denied || !active_denied
            || revoke_shared_user_page(source, USER_DATA, borrower, USER_DATA).is_err()
            || revoke_shared_user_page(source, USER_DATA, borrower, USER_DATA).is_ok()
            || map_shared_user_page(source, USER_DATA, borrower, USER_DATA).is_err()
            // SAFETY: deliberately stale authority must fail before mutation.
            || unsafe { memory::cancel_shared_mapping(old) }
        {
            return false;
        }
        for offset in 1..SHARED_MAPPING_CAPACITY {
            if map_shared_user_page(
                source,
                USER_DATA,
                borrower,
                USER_DATA + offset as u64 * PAGE_SIZE,
            )
            .is_err()
            {
                return false;
            }
        }
        if map_shared_user_page(source, USER_DATA, stranger, USER_DATA).is_ok()
            || memory::allocated_frames() != shared_baseline
            // SAFETY: pins must reject the release before scrub.
            || unsafe { memory::free_frame(grant) }
            || !copy_from_user(source, USER_DATA, &mut byte) || byte != [0xa5]
        {
            return false;
        }
        // Creator exit revokes all imported PTEs before restoring writable
        // supervisor authority/scrubbing its own primary mapping.
        if destroy_user_address_space(source).is_err() {
            return false;
        }
        for offset in 0..SHARED_MAPPING_CAPACITY {
            if translate(borrower, USER_DATA + offset as u64 * PAGE_SIZE).is_some() {
                return false;
            }
        }
        // SAFETY: IF is clear, no allocation has intervened, and all CPU user
        // roots were retired before destruction. Test-only read of scrubbed RAM.
        if unsafe {
            (0..PAGE_SIZE)
                .any(|offset| core::ptr::read_volatile((frame + offset) as *const u8) != 0)
        } || map_shared_user_page(source, USER_DATA, borrower, USER_DATA).is_ok()
            || unsafe { memory::cancel_shared_mapping(old) }
        {
            return false;
        }
        let Ok(replacement) = allocate_zeroed_frame(borrower) else {
            return false;
        };
        if map_user_page(borrower, USER_DATA, replacement, true, false).is_err()
            || !copy_to_user(borrower, USER_DATA, &[0x3c])
        {
            return false;
        }
        activate(borrower);
        // SAFETY: same VA after revocation/remap now names its live replacement.
        let remapped = unsafe { read_user_byte(USER_DATA) } == 0x3c;
        activate_kernel();
        if !remapped
            || destroy_user_address_space(borrower).is_err()
            || destroy_user_address_space(stranger).is_err()
            || memory::allocated_frames() != baseline
        {
            return false;
        }
        // Reverse teardown: borrower exit leaves the source bytes/primary pin.
        let Ok(source) = create_user_address_space() else {
            return false;
        };
        let Ok(borrower) = create_user_address_space() else {
            return false;
        };
        let Ok(grant) = allocate_zeroed_frame(source) else {
            return false;
        };
        if map_user_page(source, USER_DATA, grant, false, false).is_err()
            || map_shared_user_page(source, USER_DATA, borrower, USER_DATA).is_err()
            || destroy_user_address_space(borrower).is_err()
            || !copy_from_user(source, USER_DATA, &mut byte)
            || byte != [0]
        {
            return false;
        }
        let Ok(reused_root) = create_user_address_space() else {
            return false;
        };
        if map_shared_user_page(source, USER_DATA, borrower, USER_DATA).is_ok()
            || destroy_user_address_space(reused_root).is_err()
            || destroy_user_address_space(source).is_err()
        {
            return false;
        }
        memory::allocated_frames() == baseline && memory::snapshot().1
    })
}

#[cfg(feature = "memory-test-faults")]
pub fn run_pressure_probe() -> bool {
    crate::arch::without_interrupts(|| {
        let baseline = memory::allocated_frames();
        for _ in 0..2 {
            let Ok(space) = create_user_address_space() else {
                return false;
            };
            let mut grants = [None; kernel::frame_grant::USER_FRAME_LIMIT - 1];
            for grant in &mut grants {
                let Ok(frame) = allocate_zeroed_frame(space) else {
                    return false;
                };
                *grant = Some(frame);
            }
            let full = memory::allocated_frames();
            if allocate_zeroed_frame(space) != Err(PagingError::OutOfMemory)
                || memory::allocated_frames() != full
                || memory::owner_frames(space.owner) != kernel::frame_grant::USER_FRAME_LIMIT
            {
                return false;
            }
            let Some(buffer) = memory::alloc_frame(Owner::KERNEL, Kind::Buffer) else {
                return false;
            };
            assert!(memory::share_buffer(buffer, space.owner).is_none());
            assert!(memory::pin_device_buffer(buffer, space.owner).is_none());
            let Ok(witness) = create_user_address_space() else {
                return false;
            };
            let lease = memory::share_buffer(buffer, witness.owner).expect("independent lease");
            assert_eq!(
                destroy_user_address_space(witness),
                Err(PagingError::InvalidAddress)
            );
            // SAFETY: this simulated lease never exposed bytes, references
            // or DMA. IRQs exclude another user until retirement and release.
            unsafe {
                assert!(memory::retire_buffer_use(lease, witness.owner));
                assert!(memory::free_frame(buffer));
            }
            if destroy_user_address_space(witness) != Ok(1) {
                return false;
            }
            for grant in grants.into_iter().flatten() {
                // SAFETY: this probe retains every unpublished grant, with no
                // references, mappings or device users; IRQs remain masked.
                if !unsafe { memory::free_frame(grant) } {
                    return false;
                }
            }
            if destroy_user_address_space(space) != Ok(1) || memory::allocated_frames() != baseline
            {
                return false;
            }
        }
        true
    })
}

#[cfg(feature = "memory-test-faults")]
pub fn run_user_copy_probe() -> bool {
    crate::arch::without_interrupts(|| {
        let baseline = memory::allocated_frames();
        let Ok(space) = create_user_address_space() else {
            return false;
        };
        let Ok(other) = create_user_address_space() else {
            return false;
        };
        let Ok(data) = allocate_zeroed_frame(space) else {
            return false;
        };
        let Ok(readonly) = allocate_zeroed_frame(space) else {
            return false;
        };
        if map_user_page(space, USER_DATA, data, true, false).is_err() {
            return false;
        }
        let edge = USER_DATA + PAGE_SIZE - 1;
        if !copy_to_user(space, edge, &[0x31]) || copy_to_user(space, edge, &[0x41, 0x42]) {
            return false;
        }
        let mut byte = [0];
        if !copy_from_user(space, edge, &mut byte) || byte != [0x31] {
            return false;
        }
        if map_user_page(space, USER_DATA + PAGE_SIZE, readonly, false, false).is_err()
            || copy_to_user(space, edge, &[0x41, 0x42])
        {
            return false;
        }
        let mut pair = [0xff; 2];
        if !copy_from_user(space, edge, &mut pair)
            || pair != [0x31, 0]
            || copy_to_user(other, USER_DATA, &[7])
            || copy_to_user(space, readonly.address(), &[7])
            || copy_to_user(space, USER_DATA | (1 << 63), &[7])
        {
            return false;
        }
        pair.fill(0xff);
        if copy_from_user(other, edge, &mut pair) || pair != [0xff; 2] {
            return false;
        }
        if destroy_user_address_space(space).is_err()
            || destroy_user_address_space(other).is_err()
            || copy_from_user(space, USER_DATA, &mut pair)
            || copy_to_user(space, USER_DATA, &[])
            || memory::allocated_frames() != baseline
        {
            return false;
        }
        true
    })
}

/// Read through the actual CPU translation rather than the supervisor alias.
///
/// # Safety
/// The validation caller must mask IRQs and activate a live root containing this
/// readable user byte. AC is bounded to the read and all flags are restored;
/// no reference escapes and a missing translation deliberately faults the CPU.
#[cfg(feature = "memory-test-faults")]
unsafe fn read_user_byte(address: u64) -> u8 {
    let value: u32;
    asm!("pushfq", "pop {saved}", "mov {access}, {saved}", "or {access}, 0x40000",
        "push {access}", "popfq", "movzx {value:e}, byte ptr [{address}]",
        "push {saved}", "popfq", saved = out(reg) _, access = out(reg) _,
        value = lateout(reg) value, address = in(reg) address, options(preserves_flags));
    value as u8
}

#[cfg(feature = "memory-test-faults")]
pub fn run_heap_probe() -> bool {
    use kernel::user_heap::{Error, Heap, BASE};
    crate::arch::without_interrupts(|| {
        let baseline = memory::allocated_frames();
        let mut spaces = [None; 2];
        for slot in &mut spaces {
            let Ok(space) = create_user_address_space() else {
                return false;
            };
            let Ok(data) = allocate_zeroed_frame(space) else {
                return false;
            };
            if map_user_page(space, USER_DATA, data, true, false).is_err() {
                return false;
            }
            *slot = Some(space);
        }
        let [Some(first), Some(other)] = spaces else {
            return false;
        };
        let constructed = memory::allocated_frames();
        let mut heap = Heap::new();
        let mut backend = UserHeapBackend(first);
        for cutoff in 0..32 {
            memory::fail_after(Some(cutoff));
            let result = heap.map(32, &mut backend);
            memory::fail_after(None);
            if result != Err(Error::Unavailable)
                || heap.mapped_pages() != 0
                || memory::allocated_frames() != constructed
                || translate(first, BASE).is_some()
            {
                return false;
            }
        }
        if heap.map(32, &mut backend) != Ok(BASE)
            || heap.map(1, &mut backend) != Err(Error::Unavailable)
            || unmap_heap_page(other, BASE) != Err(PagingError::MissingMapping)
            || unmap_heap_page(first, USER_DATA) != Err(PagingError::InvalidAddress)
            || !copy_to_user(first, BASE, &[0xa5])
        {
            return false;
        }
        activate(first);
        // SAFETY: the probe owns the live heap mapping and masks IRQs. Warm
        // its translation before denial/unmap; verify denied mutation keeps it.
        let warm = unsafe { read_user_byte(BASE) } == 0xa5;
        let active_denied = unmap_heap_page(first, BASE) == Err(PagingError::ActiveAddressSpace);
        // SAFETY: active-root denial cannot remove the still-owned mapping.
        let denied_intact = unsafe { read_user_byte(BASE) } == 0xa5;
        activate_kernel();
        let mut byte = [0];
        if !warm
            || !active_denied
            || !denied_intact
            || !copy_from_user(first, BASE, &mut byte)
            || byte != [0xa5]
            || heap.unmap(BASE, 32, &mut backend).is_err()
            || heap.unmap(BASE, 1, &mut backend) != Err(Error::InvalidArgument)
            || memory::allocated_frames() != constructed
            || heap.map(2, &mut backend) != Ok(BASE)
        {
            return false;
        }
        // The original heap translations were warm before production unmap.
        // Re-enter the same root/VA after remap and require zeroed replacement
        // bytes through the CPU, while a peer root retains different bytes.
        let mut other_heap = Heap::new();
        let mut other_backend = UserHeapBackend(other);
        if other_heap.map(1, &mut other_backend) != Ok(BASE) || !copy_to_user(other, BASE, &[0xb2])
        {
            return false;
        }
        for (space, expected) in [(first, 0), (other, 0xb2), (first, 0)] {
            activate(space);
            // SAFETY: both heap ledgers own the exact active mapping; local
            // IRQ exclusion and bounded AC access follow read_user_byte.
            let matches = unsafe { read_user_byte(BASE) } == expected;
            activate_kernel();
            if !matches {
                return false;
            }
        }
        let mut zero = [0xff; PAGE_SIZE as usize];
        if !copy_from_user(first, BASE, &mut zero)
            || zero.iter().any(|&byte| byte != 0)
            || heap.unmap(BASE + PAGE_SIZE, 1, &mut backend).is_err()
            || !copy_to_user(first, BASE + PAGE_SIZE - 1, &[0x5a])
            || copy_to_user(first, BASE + PAGE_SIZE - 1, &[0x11, 0x22])
            || !copy_from_user(first, BASE + PAGE_SIZE - 1, &mut byte)
            || byte != [0x5a]
        {
            return false;
        }
        // Deliberately leave one live heap page: the same walker used by exit,
        // fault and kill must reclaim it along with all roots and tables.
        destroy_user_address_space(first).is_ok()
            && destroy_user_address_space(other).is_ok()
            && memory::allocated_frames() == baseline
    })
}

#[cfg(feature = "memory-test-faults")]
pub fn run_translation_probe() -> bool {
    crate::arch::without_interrupts(|| {
        let baseline = memory::allocated_frames();
        let Ok(first) = create_user_address_space() else {
            return false;
        };
        let Ok(other) = create_user_address_space() else {
            return false;
        };
        for (space, value) in [(first, 0xa1), (other, 0xb2)] {
            let Ok(grant) = allocate_zeroed_frame(space) else {
                return false;
            };
            if map_user_page(space, USER_DATA, grant, true, false).is_err()
                || !copy_to_user(space, USER_DATA, &[value])
            {
                return false;
            }
        }
        for (space, expected) in [(first, 0xa1), (other, 0xb2), (first, 0xa1)] {
            activate(space);
            // SAFETY: exact fixture mapping and AC/IRQ contract above.
            if unsafe { read_user_byte(USER_DATA) } != expected {
                return false;
            }
        }
        activate_kernel();
        if destroy_user_address_space(first).is_err() {
            return false;
        }
        let Ok(reused) = create_user_address_space() else {
            return false;
        };
        let Ok(grant) = allocate_zeroed_frame(reused) else {
            return false;
        };
        if map_user_page(reused, USER_DATA, grant, true, false).is_err()
            || !copy_to_user(reused, USER_DATA, &[0xc3])
        {
            return false;
        }
        activate(reused);
        // SAFETY: exact live replacement mapping, never a stale grant.
        let replaced = unsafe { read_user_byte(USER_DATA) } == 0xc3;
        activate_kernel();
        replaced
            && destroy_user_address_space(reused).is_ok()
            && destroy_user_address_space(other).is_ok()
            && memory::allocated_frames() == baseline
    })
}
