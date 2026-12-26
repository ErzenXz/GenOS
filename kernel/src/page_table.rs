//! Transactional supervisor page-table cloning. Leaf frames stay owned by
//! their original subsystem; only newly allocated table pages are rolled back.
pub const PRESENT: u64 = 1;
pub const USER: u64 = 4;
pub const HUGE: u64 = 128;
pub const ADDRESS_MASK: u64 = 0x000f_ffff_ffff_f000;

/// Read one entry without borrowing a table that the MMU can update.
///
/// # Safety
/// `table` points to 512 initialized, aligned, live u64 entries. The caller
/// protects the table lifetime and excludes software topology mutation. Hardware
/// accessed/dirty updates are allowed; this does not provide SMP synchronization.
#[inline(always)]
pub unsafe fn read_entry(table: *const u64, slot: usize) -> u64 {
    assert!(slot < 512);
    // SAFETY: the caller establishes live table storage; the index is bounded
    // before pointer arithmetic. No Rust reference to hardware-owned bytes forms.
    unsafe { core::ptr::read_volatile(table.add(slot)) }
}

/// Copy an entry from a private inactive table, without borrowing its storage.
///
/// # Safety
/// As for read_entry, but the table must also be unreachable by hardware walks:
/// its owning root is inactive and prior translations have been retired. No
/// CPU/device/software writer may access these entries during the operation.
#[inline(always)]
pub unsafe fn read_inactive_entry(table: *const u64, slot: usize) -> u64 {
    assert!(slot < 512);
    // SAFETY: the caller excludes all writers and keeps this aligned table live.
    // The checked slot is in bounds; a copied raw load creates no Rust borrow.
    unsafe { *table.add(slot) }
}

/// Write one entry without creating an escaping mutable table reference.
///
/// # Safety
/// As for read_entry, with software mutation authority for this entry. The caller
/// must publish initialized children first and retire translations before reuse.
#[inline(always)]
pub unsafe fn write_entry(table: *mut u64, slot: usize, entry: u64) {
    assert!(slot < 512);
    // SAFETY: live writable storage and mutation authority are caller obligations;
    // the checked index keeps this volatile access within the table allocation.
    unsafe { core::ptr::write_volatile(table.add(slot), entry) }
}

/// Table IDs accepted by read/write must refer to live, uniquely owned table
/// storage. Allocation supplies a zeroed table; release accepts allocations
/// from this instance only. A clone caller guarantees the source tree is valid.
///
/// # Safety
/// Implementations must preserve these lifetime/ownership obligations, and
/// callers of read/write must supply valid table IDs and indices below 512.
pub unsafe trait TableMemory {
    fn allocate(&mut self) -> Option<u64>;
    /// # Safety
    /// `table` is live and `slot < 512`.
    unsafe fn read(&self, table: u64, slot: usize) -> u64;
    /// # Safety
    /// `table` is live, exclusively owned and `slot < 512`.
    unsafe fn write(&mut self, table: u64, slot: usize, entry: u64);
    fn release(&mut self, table: u64);
}

/// Admit only the bounded identity map retained by the reference loader. Any
/// extra virtual alias would escape the kernel's physical permission policy.
/// This walks before cloning/allocation; rejection leaves the firmware tree
/// untouched. A maximum depth of four also bounds malformed table cycles.
///
/// # Safety
/// As for `clone_supervisor`, every present child points to readable table RAM.
pub unsafe fn identity_mappings(memory: &impl TableMemory, root: u64) -> bool {
    unsafe fn walk(memory: &impl TableMemory, table: u64, level: u8, base: u64) -> bool {
        let shift = 12 + 9 * (level - 1);
        for slot in 0..512 {
            let entry = memory.read(table, slot);
            if entry & PRESENT == 0 {
                continue;
            }
            let virtual_address = base + ((slot as u64) << shift);
            if virtual_address >= crate::user_copy::USER_BASE || (level == 4 && entry & HUGE != 0) {
                return false;
            }
            if level == 1 || entry & HUGE != 0 {
                let mask = ADDRESS_MASK & !((1u64 << shift) - 1);
                if entry & mask != virtual_address {
                    return false;
                }
            } else if !walk(memory, entry & ADDRESS_MASK, level - 1, virtual_address) {
                return false;
            }
        }
        true
    }
    walk(memory, root, 4, 0)
}

/// # Safety
/// Source is a valid live page-table tree of the given depth (1..=4). No
/// software writer mutates its topology during this bounded traversal. A
/// hardware implementation must tolerate accessed/dirty flag updates.
pub unsafe fn clone_supervisor(
    memory: &mut impl TableMemory,
    source: u64,
    level: u8,
) -> Option<u64> {
    if !(1..=4).contains(&level) {
        return None;
    }
    let destination = memory.allocate()?;
    for slot in 0..512 {
        let entry = memory.read(source, slot);
        if entry & PRESENT == 0 {
            continue;
        }
        if level == 1 || (level <= 3 && entry & HUGE != 0) {
            memory.write(destination, slot, entry & !USER);
        } else {
            let Some(child) = clone_supervisor(memory, entry & ADDRESS_MASK, level - 1) else {
                release_clone(memory, destination, level);
                return None;
            };
            memory.write(destination, slot, child | (entry & !ADDRESS_MASK & !USER));
        }
    }
    Some(destination)
}

/// # Safety
/// Root is a private tree returned or partially built by clone_supervisor.
/// Leaf frames are borrowed; every non-leaf child is a new table allocation.
/// `level` must match the clone's depth (1..=4). The root must be unpublished,
/// with all CPU translations retired, before any table can be released.
pub unsafe fn release_clone(memory: &mut impl TableMemory, root: u64, level: u8) {
    if level > 1 {
        for slot in 0..512 {
            let entry = memory.read(root, slot);
            if entry & PRESENT != 0 && !(level <= 3 && entry & HUGE != 0) {
                // Revoke the parent's edge before its child can be reclaimed.
                memory.write(root, slot, 0);
                release_clone(memory, entry & ADDRESS_MASK, level - 1);
            }
        }
    }
    memory.release(root);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectionError {
    InvalidAddress,
    MissingMapping,
    OutOfMemory,
}

/// Stage a complete bootstrap operation. The active root keeps its identity.
/// No fallible steps remain once the first root entry changes.
///
/// # Safety
/// Caller exclusively owns a cloned four-level supervisor tree, excludes IRQs
/// and other walkers except the BSP MMU, and preserves all live identity accesses.
/// The editor may only tighten leaves or split them into owned tables. The
/// retirement callback must invalidate all prior walks before returning.
pub unsafe fn edit_supervisor<M: TableMemory>(
    memory: &mut M,
    root: u64,
    edit: impl FnOnce(&mut M, u64) -> Result<(), ProtectionError>,
    retire: impl FnOnce(),
) -> Result<(), ProtectionError> {
    let stage = clone_supervisor(memory, root, 4).ok_or(ProtectionError::OutOfMemory)?;
    let result = edit(memory, stage);
    if result.is_ok() {
        for slot in 0..512 {
            let old = memory.read(root, slot);
            let new = memory.read(stage, slot);
            memory.write(root, slot, new);
            memory.write(stage, slot, old);
        }
        retire();
    }
    // On rejection the stage was never reachable. On commit it now owns
    // the detached old hierarchy, after retirement of cached translations.
    release_clone(memory, stage, 4);
    result
}

/// Tighten one supervisor leaf in a disposable stage. On failure discard
/// the entire stage, including any partially completed huge-page splits.
///
/// # Safety
/// The caller owns an inactive identity tree cloned by edit_supervisor.
pub unsafe fn tighten(
    memory: &mut impl TableMemory,
    root: u64,
    address: u64,
    writable: bool,
    executable: bool,
) -> Result<(), ProtectionError> {
    const WRITABLE: u64 = 2;
    const NO_EXECUTE: u64 = 1 << 63;
    const PAGE_SIZE: u64 = 4096;
    let index = |a: u64, shift: u32| ((a >> shift) & 511) as usize;
    if !address.is_multiple_of(PAGE_SIZE)
        || !(PAGE_SIZE..crate::user_copy::USER_BASE).contains(&address)
        || (writable && executable)
    {
        return Err(ProtectionError::InvalidAddress);
    }
    let mut current = root;
    for shift in [39, 30, 21] {
        let slot = index(address, shift);
        let mut entry = memory.read(current, slot);
        if entry & PRESENT == 0 || entry & USER != 0 {
            return Err(ProtectionError::MissingMapping);
        }
        // This API only tightens effective permissions. Relaxing a leaf
        // cannot override an ancestor restriction (including one copied
        // from a huge mapping), so reject such requests explicitly.
        if (writable && entry & WRITABLE == 0) || (executable && entry & NO_EXECUTE != 0) {
            return Err(ProtectionError::InvalidAddress);
        }
        if entry & HUGE != 0 {
            if shift == 39 {
                return Err(ProtectionError::InvalidAddress);
            }

            let child = memory.allocate().ok_or(ProtectionError::OutOfMemory)?;
            let mask = ADDRESS_MASK & !((1u64 << shift) - 1);
            let base = entry & mask;
            let mut flags = entry & !mask;
            let step = if shift == 30 { 1 << 21 } else { PAGE_SIZE };
            if shift == 21 {
                let pat = flags & (1 << 12) != 0;
                flags &= !(HUGE | (1 << 12));
                if pat {
                    flags |= 1 << 7;
                }
            }
            for leaf in 0..512 {
                memory.write(child, leaf, (base + leaf as u64 * step) | flags);
            }
            // Leaf-only PAT/dirty/global attributes must not become
            // table-address bits or reserved bits in the parent.
            entry = child | (entry & (0x3f | NO_EXECUTE));
            memory.write(current, slot, entry);
        }
        current = entry & ADDRESS_MASK;
    }
    let slot = index(address, 12);
    let mut entry = memory.read(current, slot);
    if entry & PRESENT == 0 || entry & USER != 0 {
        return Err(ProtectionError::MissingMapping);
    }
    if (writable && entry & WRITABLE == 0) || (executable && entry & NO_EXECUTE != 0) {
        return Err(ProtectionError::InvalidAddress);
    }
    entry &= !(WRITABLE | NO_EXECUTE);
    if writable {
        entry |= WRITABLE;
    }
    if !executable {
        entry |= NO_EXECUTE;
    }
    memory.write(current, slot, entry);
    Ok(())
}
/// Preflight private table identities before following any child pointer.
/// Even an empty table cannot appear twice. Counting frames alone would miss
/// a duplicated edge balanced by an unreachable grant.
pub struct PrivateTables {
    seen: [u64; crate::frame_grant::USER_FRAME_LIMIT],
    count: usize,
    pub imports: usize,
}
impl PrivateTables {
    pub fn rooted(root: u64) -> Self {
        let mut tables = Self {
            seen: [0; crate::frame_grant::USER_FRAME_LIMIT],
            count: 0,
            imports: 0,
        };
        assert!(tables.visit(root));
        tables
    }
    pub fn visit(&mut self, frame: u64) -> bool {
        if frame == 0 || self.count == self.seen.len() || self.seen[..self.count].contains(&frame) {
            return false;
        }
        self.seen[self.count] = frame;
        self.count += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    struct Memory {
        tables: BTreeMap<u64, [u64; 512]>,
        owned: BTreeSet<u64>,
        next: u64,
        budget: usize,
    }
    // SAFETY: BTreeMap owns each table independently and bounds-checks access.
    unsafe impl TableMemory for Memory {
        fn allocate(&mut self) -> Option<u64> {
            if self.budget == 0 {
                return None;
            }
            self.budget -= 1;
            self.next += 0x1000;
            self.tables.insert(self.next, [0; 512]);
            self.owned.insert(self.next);
            Some(self.next)
        }
        unsafe fn read(&self, table: u64, slot: usize) -> u64 {
            self.tables[&table][slot]
        }
        unsafe fn write(&mut self, table: u64, slot: usize, entry: u64) {
            self.tables.get_mut(&table).unwrap()[slot] = entry;
        }
        fn release(&mut self, table: u64) {
            // No still-owned table may retain an edge into reclaimed storage.
            for parent in &self.owned {
                assert!(self.tables[parent]
                    .iter()
                    .all(|entry| entry & PRESENT == 0 || entry & ADDRESS_MASK != table));
            }
            assert!(self.owned.remove(&table));
            self.tables.remove(&table).unwrap();
        }
    }
    #[test]
    fn private_tables_reject_each_back_edge_and_exhaustion_without_consuming_slots() {
        let mut tables = PrivateTables::rooted(4096);
        for n in 1..=crate::frame_grant::USER_FRAME_LIMIT {
            for previous in 1..=n {
                assert!(!tables.visit(previous as u64 * 4096));
                assert_eq!(tables.count, n);
            }
            assert_eq!(
                tables.visit((n as u64 + 1) * 4096),
                n < crate::frame_grant::USER_FRAME_LIMIT
            );
        }
    }

    #[test]
    fn supervisor_batch_discards_every_failed_prefix_and_split() {
        const ROOT: u64 = 0x80000000;
        const CHILD: u64 = ROOT + 4096;
        const NX: u64 = 1 << 63;
        let mut memory = Memory {
            tables: BTreeMap::from([(ROOT, [0; 512]), (CHILD, [0; 512])]),
            owned: BTreeSet::from([ROOT, CHILD]),
            next: CHILD,
            budget: 0,
        };
        memory.tables.get_mut(&ROOT).unwrap()[0] = CHILD | 3;
        memory.tables.get_mut(&CHILD).unwrap()[0] = 3 | HUGE | 4096;
        let before = memory.tables.clone();
        let pages = [4096, 8192, 1 << 21];
        // Two cloned tables, one 1 GiB split and two 2 MiB splits.
        // SAFETY: exclusively owned fixture IDs, no hardware walker. Never
        // install a failed stage and explicitly retire the successful tree.
        unsafe {
            for _ in 0..2 {
                for (budget, prefix) in (0..5).map(|n| (n, 4)).chain((0..=3).map(|n| (5, n))) {
                    memory.budget = budget;
                    let result = edit_supervisor(
                        &mut memory,
                        ROOT,
                        |m, r| {
                            for &page in pages.iter().take(prefix) {
                                tighten(m, r, page, false, false)?;
                            }
                            tighten(m, r, 4096, true, true)
                        },
                        || panic!("failed stage reached hardware"),
                    );
                    assert_eq!(
                        result,
                        Err(if budget < 5 {
                            ProtectionError::OutOfMemory
                        } else {
                            ProtectionError::InvalidAddress
                        })
                    );
                    assert_eq!(memory.tables, before);
                    assert_eq!(memory.owned, BTreeSet::from([ROOT, CHILD]));
                }
            }
            memory.budget = 5;
            let mut flushes = 0;
            edit_supervisor(
                &mut memory,
                ROOT,
                |m, r| {
                    for page in pages {
                        tighten(m, r, page, false, false)?;
                    }
                    Ok(())
                },
                || flushes += 1,
            )
            .unwrap();
            assert_eq!(flushes, 1);
            assert!(!memory.owned.contains(&CHILD));
            let pdpt = memory.read(ROOT, 0) & ADDRESS_MASK;
            let pd = memory.read(pdpt, 0) & ADDRESS_MASK;
            let pt = memory.read(pd, 0) & ADDRESS_MASK;
            assert_eq!(memory.read(pt, 1), 4096 | NX | PRESENT | HUGE);
            assert_eq!(memory.read(pt, 3), 12288 | 3 | HUGE);
            assert_eq!(memory.read(pd, 2), (2 << 21) | 3 | HUGE | 4096);
            release_clone(&mut memory, ROOT, 4);
            assert!(memory.owned.is_empty() && memory.tables.is_empty());
        }
    }

    #[test]
    fn volatile_entries_preserve_neighbors_and_observe_updates() {
        let mut entries = [0u64; 512];
        let pointer = entries.as_mut_ptr();
        // SAFETY: this fixture owns the live aligned array until all raw accesses
        // finish. Sequential writes simulate MMU flags without a host data race.
        unsafe {
            for slot in 0..512 {
                write_entry(pointer, slot, (slot as u64 + 1) << 12 | PRESENT);
            }
            for slot in 0..512 {
                let original = (slot as u64 + 1) << 12 | PRESENT;
                assert_eq!(read_entry(pointer, slot), original);
                pointer.add(slot).write_volatile(original | 0x60);
                assert_eq!(read_entry(pointer, slot), original | 0x60);
                write_entry(pointer, slot, 0);
            }
        }
        assert_eq!(entries, [0; 512]);
    }

    #[test]
    fn inactive_entries_copy_values_without_retaining_table_borrows() {
        let mut entries = [0u64; 512];
        let pointer = entries.as_mut_ptr();
        // SAFETY: independent fixture RAM has no hardware walkers or other
        // writers. Every copied result is a value, not a retained table borrow.
        unsafe {
            for slot in 0..512 {
                pointer.add(slot).write((slot as u64 + 1) << 12 | PRESENT);
                let entry = read_inactive_entry(pointer, slot);
                pointer.add(slot).write(0);
                assert_eq!(entry, (slot as u64 + 1) << 12 | PRESENT);
                assert_eq!(read_inactive_entry(pointer, slot), 0);
            }
        }
        assert_eq!(entries, [0; 512]);
    }

    #[test]
    fn invalid_entry_indices_fail_before_pointer_access() {
        for slot in [512, usize::MAX] {
            // SAFETY: deliberately invalid pointers must never be accessed: the
            // index assertion precedes pointer arithmetic or a volatile access.
            assert!(
                std::panic::catch_unwind(|| unsafe { read_entry(core::ptr::null(), slot) })
                    .is_err()
            );
            assert!(std::panic::catch_unwind(|| unsafe {
                write_entry(core::ptr::null_mut(), slot, u64::MAX)
            })
            .is_err());
            assert!(std::panic::catch_unwind(|| unsafe {
                read_inactive_entry(core::ptr::null(), slot)
            })
            .is_err());
        }
    }
    fn source() -> Memory {
        let mut tables = BTreeMap::new();
        for id in 1..=7 {
            tables.insert(id * 0x1000, [0; 512]);
        }
        tables.get_mut(&0x1000).unwrap()[0] = 0x2007;
        tables.get_mut(&0x1000).unwrap()[1] = 0x3007;
        tables.get_mut(&0x2000).unwrap()[0] = 0x4007;
        tables.get_mut(&0x3000).unwrap()[0] = 0x5007;
        tables.get_mut(&0x4000).unwrap()[0] = 0x6007;
        tables.get_mut(&0x5000).unwrap()[0] = 0x7007;
        tables.get_mut(&0x6000).unwrap()[0] = 0x1234007;
        tables.get_mut(&0x7000).unwrap()[0] = 0x5678007;
        tables.get_mut(&0x3000).unwrap()[5] = 0x80000087; // borrowed 1 GiB leaf
        Memory {
            tables,
            owned: BTreeSet::new(),
            next: 0x100000,
            budget: 0,
        }
    }
    #[test]
    fn firmware_aliases_and_user_window_are_rejected_before_cloning() {
        let mut memory = source();
        memory.tables.get_mut(&0x1000).unwrap().fill(0);
        memory.tables.get_mut(&0x2000).unwrap().fill(0);
        memory.tables.get_mut(&0x1000).unwrap()[0] = 0x2003;
        memory.tables.get_mut(&0x2000).unwrap()[0] = 0x83;
        memory.tables.get_mut(&0x2000).unwrap()[1] = 0x4000_0083;
        let original = memory.tables.clone();
        // SAFETY: all fixture child tables are present initialized storage.
        unsafe {
            assert!(identity_mappings(&memory, 0x1000));
            assert_eq!(memory.tables, original);
            memory.tables.get_mut(&0x2000).unwrap()[1] = 0x83;
            assert!(!identity_mappings(&memory, 0x1000));
            memory.tables.get_mut(&0x2000).unwrap()[1] = 0x4000_0083;
            memory.tables.get_mut(&0x1000).unwrap()[128] = 0x2003;
            assert!(!identity_mappings(&memory, 0x1000));
            memory.tables.get_mut(&0x1000).unwrap()[128] = 0;
            memory.tables.get_mut(&0x1000).unwrap()[0] |= HUGE;
            assert!(!identity_mappings(&memory, 0x1000));
        }
        assert!(memory.owned.is_empty());
    }
    #[test]
    fn every_allocation_failure_restores_the_exact_source_and_frame_set() {
        for budget in 0..7 {
            let mut memory = source();
            memory.budget = budget;
            let baseline = memory.tables.clone();
            // SAFETY: fixture is a fully initialized four-level tree.
            assert!(unsafe { clone_supervisor(&mut memory, 0x1000, 4) }.is_none());
            assert!(memory.owned.is_empty());
            assert_eq!(memory.tables, baseline);
        }
    }
    #[test]
    fn invalid_clone_depth_does_not_read_or_allocate() {
        for level in [0, 5, u8::MAX] {
            let mut memory = source();
            memory.budget = 7;
            let baseline = memory.tables.clone();
            // SAFETY: invalid depth is rejected before source access, so a
            // deliberately absent table ID cannot reach the backend's read.
            assert!(unsafe { clone_supervisor(&mut memory, u64::MAX, level) }.is_none());
            assert_eq!(memory.budget, 7);
            assert_eq!(memory.tables, baseline);
            assert!(memory.owned.is_empty());
        }
    }

    #[test]
    fn cyclic_identity_tree_rejects_without_mutation_or_allocation() {
        let mut memory = source();
        memory.tables.get_mut(&0x1000).unwrap().fill(0);
        memory.tables.get_mut(&0x1000).unwrap()[0] = 0x1003;
        memory.budget = 7;
        let baseline = memory.tables.clone();
        // SAFETY: the cycle always points to readable initialized table RAM.
        // Its finite depth becomes a nonidentity leaf and must fail admission.
        assert!(!unsafe { identity_mappings(&memory, 0x1000) });
        assert_eq!(memory.tables, baseline);
        assert_eq!(memory.budget, 7);
        assert!(memory.owned.is_empty());
    }

    #[test]
    fn success_removes_user_bits_without_owning_or_freeing_leaf_frames() {
        let mut memory = source();
        memory.budget = 7;
        let baseline = memory.tables.clone();
        // SAFETY: valid fixture tree; returned clone remains exclusively owned.
        unsafe {
            let root = clone_supervisor(&mut memory, 0x1000, 4).unwrap();
            assert_eq!(memory.owned.len(), 7);
            for table in &memory.owned {
                assert!(memory.tables[table].iter().all(|entry| entry & USER == 0));
            }
            release_clone(&mut memory, root, 4);
        }
        assert_eq!(memory.tables, baseline);
        assert!(memory.owned.is_empty());
    }
}
