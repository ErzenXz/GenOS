//! Bounded, opt-in firmware handoff for AP parking. No AP is started here.

const TABLE_LIMIT: usize = 4096;
const HEADER_BYTES: usize = 36;
pub const TRAMPOLINE_ADDRESS: u64 = 0x8000;

fn contains(region_start: u64, pages: u64, address: u64, length: usize) -> bool {
    address != 0
        && length != 0
        && length <= TABLE_LIMIT
        && region_start <= address
        && address.checked_add(length as u64).is_some_and(|end| {
            pages
                .checked_mul(4096)
                .and_then(|size| region_start.checked_add(size))
                .is_some_and(|limit| end <= limit)
        })
}

fn reserve<A: crate::pages::PageAllocator>(
    data: A,
    low: A,
) -> Result<(crate::pages::Pages<A>, crate::pages::Pages<A>), A::Error> {
    let copy = crate::pages::Pages::allocate(data, None, 1, false)?;
    let trampoline = crate::pages::Pages::allocate(low, Some(TRAMPOLINE_ADDRESS), 1, true)?;
    Ok((copy, trampoline))
}

fn checksum(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) == 0
}

fn table_length(header: &[u8], signature: &[u8; 4]) -> Option<usize> {
    if header.len() < HEADER_BYTES || &header[..4] != signature {
        return None;
    }
    let length = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
    (HEADER_BYTES..=TABLE_LIMIT)
        .contains(&length)
        .then_some(length)
}

fn valid_table(bytes: &[u8], signature: &[u8; 4]) -> bool {
    table_length(bytes, signature) == Some(bytes.len()) && checksum(bytes)
}

fn xsdt_address(rsdp: &[u8]) -> Option<u64> {
    if rsdp.len() != HEADER_BYTES
        || &rsdp[..8] != b"RSD PTR "
        || rsdp[15] < 2
        || u32::from_le_bytes(rsdp[20..24].try_into().ok()?) != HEADER_BYTES as u32
        || !checksum(&rsdp[..20])
        || !checksum(rsdp)
    {
        return None;
    }
    let address = u64::from_le_bytes(rsdp[24..32].try_into().ok()?);
    (address != 0).then_some(address)
}

#[cfg(target_os = "uefi")]
mod firmware {
    use super::*;
    use crate::pages::{Pages, UefiAllocator};
    use genos_abi::BootInfo;
    use uefi::{boot, mem::memory_map::MemoryMap, table::cfg::ConfigTableEntry, Status};

    pub struct Prepared {
        madt: Pages<UefiAllocator>,
        trampoline: Pages<UefiAllocator>,
    }

    impl Prepared {
        pub fn retain(self) {
            self.madt.retain();
            self.trampoline.retain();
        }
    }

    pub fn prepare(info: &mut BootInfo) -> Result<Prepared, Status> {
        let rsdp = uefi::system::with_config_table(|entries| {
            entries
                .iter()
                .find(|entry| entry.guid == ConfigTableEntry::ACPI2_GUID)
                .map(|entry| entry.address as u64)
        })
        .ok_or(Status::NOT_FOUND)?;
        let map = boot::memory_map(boot::MemoryType::LOADER_DATA).map_err(|e| e.status())?;
        // Every read is contained within one firmware-owned ACPI descriptor.
        // Reject overflow, unbacked, MMIO and conventional RAM before dereference.
        let read = |address: u64, length: usize| -> Result<&[u8], Status> {
            if !map.entries().any(|region| {
                matches!(
                    region.ty,
                    boot::MemoryType::ACPI_RECLAIM | boot::MemoryType::ACPI_NON_VOLATILE
                ) && contains(region.phys_start, region.page_count, address, length)
            }) {
                return Err(Status::LOAD_ERROR);
            }
            // SAFETY: the pre-exit memory map establishes a live identity-mapped
            // ACPI allocation covering the bounded byte range. Firmware tables
            // remain immutable while this BSP copies them; references do not
            // escape prepare, and no boot-service exit occurs in this scope.
            Ok(unsafe { core::slice::from_raw_parts(address as *const u8, length) })
        };
        let xsdt = xsdt_address(read(rsdp, HEADER_BYTES)?).ok_or(Status::LOAD_ERROR)?;
        let length = table_length(read(xsdt, HEADER_BYTES)?, b"XSDT").ok_or(Status::LOAD_ERROR)?;
        let bytes = read(xsdt, length)?;
        if !valid_table(bytes, b"XSDT") || !(length - HEADER_BYTES).is_multiple_of(8) {
            return Err(Status::LOAD_ERROR);
        }
        let mut madt = None;
        for entry in bytes[HEADER_BYTES..].chunks_exact(8) {
            let address = u64::from_le_bytes(entry.try_into().unwrap());
            let header = read(address, HEADER_BYTES)?;
            if &header[..4] != b"APIC" {
                continue;
            }
            if madt.is_some() {
                return Err(Status::LOAD_ERROR);
            }
            let length = table_length(header, b"APIC").ok_or(Status::LOAD_ERROR)?;
            let bytes = read(address, length)?;
            if length < 44 || !valid_table(bytes, b"APIC") {
                return Err(Status::LOAD_ERROR);
            }
            madt = Some(bytes);
        }
        let madt = madt.ok_or(Status::NOT_FOUND)?;
        // RAII frees the first allocation if the exact low-page reservation or
        // any later preparation fails. Neither owner is retained before success.
        let (copy, trampoline) = reserve(UefiAllocator, UefiAllocator)?;
        // SAFETY: these fresh exclusive page owners cover both writes; source
        // firmware bytes are disjoint and remain live until their complete copy.
        // Zero the remaining bytes so the handoff publishes no allocator residue.
        unsafe {
            core::ptr::write_bytes(copy.as_ptr(), 0, TABLE_LIMIT);
            core::ptr::copy_nonoverlapping(madt.as_ptr(), copy.as_ptr(), madt.len());
            core::ptr::write_bytes(trampoline.as_ptr(), 0, TABLE_LIMIT);
        }
        use alloc::format;
        let command_bytes = info
            .cmdline
            .get(..info.cmdline_len as usize)
            .ok_or(Status::LOAD_ERROR)?;
        let original = core::str::from_utf8(command_bytes).map_err(|_| Status::LOAD_ERROR)?;
        let command = format!("{original} smp_madt={:x}", copy.address());
        if command.len() > info.cmdline.len() {
            return Err(Status::LOAD_ERROR);
        }
        info.set_cmdline(&command);
        Ok(Prepared {
            madt: copy,
            trampoline,
        })
    }
}

#[cfg(target_os = "uefi")]
pub use firmware::{prepare, Prepared};

#[cfg(test)]
mod tests {
    use super::*;

    fn table(length: usize) -> alloc::vec::Vec<u8> {
        let mut bytes = alloc::vec![0; length];
        bytes[..4].copy_from_slice(b"APIC");
        bytes[4..8].copy_from_slice(&(length as u32).to_le_bytes());
        bytes[9] = 0u8.wrapping_sub(bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
        bytes
    }

    #[test]
    fn allocation_failures_reclaim_every_owned_page() {
        use core::cell::Cell;
        struct Allocator<'a> {
            live: &'a Cell<usize>,
            fail: bool,
            expected: Option<u64>,
        }
        // SAFETY: synthetic addresses are never dereferenced; the counter models
        // exact allocation ownership and each successful pair has distinct pages.
        unsafe impl crate::pages::PageAllocator for Allocator<'_> {
            type Error = ();
            fn allocate(&self, address: Option<u64>, pages: usize, code: bool) -> Result<u64, ()> {
                assert_eq!(address, self.expected);
                assert_eq!(pages, 1);
                assert_eq!(code, address.is_some());
                if self.fail {
                    return Err(());
                }
                self.live.set(self.live.get() + 1);
                Ok(address.unwrap_or(0x100000))
            }
            unsafe fn free(&self, _: u64, pages: usize) {
                assert_eq!(pages, 1);
                self.live.set(self.live.get().checked_sub(1).unwrap());
            }
        }
        for fail in [Some(0), Some(1), None] {
            let live = Cell::new(0);
            let result = reserve(
                Allocator {
                    live: &live,
                    fail: fail == Some(0),
                    expected: None,
                },
                Allocator {
                    live: &live,
                    fail: fail == Some(1),
                    expected: Some(TRAMPOLINE_ADDRESS),
                },
            );
            assert_eq!(result.is_ok(), fail.is_none());
            assert_eq!(live.get(), if fail.is_none() { 2 } else { 0 });
            drop(result);
            assert_eq!(live.get(), 0);
        }
    }

    #[test]
    fn physical_ranges_reject_overflow_truncation_and_empty_reads() {
        assert!(contains(0x1000, 2, 0x1800, 4096));
        assert!(contains(0x1000, 1, 0x1000, 4096));
        for (start, pages, address, bytes) in [
            (0x1000, 1, 0xfff, 1),
            (0x1000, 1, 0x2000, 1),
            (0x1000, 1, 0x1000, 4097),
            (0x1000, 1, 0x1000, 0),
            (0, 1, 0, 36),
            (0, u64::MAX, 0x1000, 36),
            (u64::MAX - 4095, 1, u64::MAX - 35, 36),
        ] {
            assert!(!contains(start, pages, address, bytes));
        }
        assert_eq!(TRAMPOLINE_ADDRESS & 4095, 0);
        assert!(TRAMPOLINE_ADDRESS < 0x100000);
    }

    #[test]
    fn table_bounds_checksum_and_signature() {
        let bytes = table(44);
        assert!(valid_table(&bytes, b"APIC"));
        assert!(!valid_table(&bytes, b"XSDT"));
        for length in 0..44 {
            assert!(!valid_table(&bytes[..length], b"APIC"));
        }
        let mut corrupted = bytes.clone();
        corrupted[43] ^= 1;
        assert!(!valid_table(&corrupted, b"APIC"));
        assert!(valid_table(&table(TABLE_LIMIT), b"APIC"));
        assert!(!valid_table(&table(TABLE_LIMIT + 1), b"APIC"));
    }

    #[test]
    fn rsdp_requires_both_checksums_revision_and_bounded_length() {
        let mut bytes = [0u8; HEADER_BYTES];
        bytes[..8].copy_from_slice(b"RSD PTR ");
        bytes[15] = 2;
        bytes[20..24].copy_from_slice(&(HEADER_BYTES as u32).to_le_bytes());
        bytes[24..32].copy_from_slice(&0x123400u64.to_le_bytes());
        bytes[8] = 0u8.wrapping_sub(bytes[..20].iter().fold(0u8, |a, b| a.wrapping_add(*b)));
        bytes[32] = 0u8.wrapping_sub(bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
        assert_eq!(xsdt_address(&bytes), Some(0x123400));
        for index in 0..HEADER_BYTES {
            let mut bad = bytes;
            bad[index] ^= 1;
            assert_eq!(xsdt_address(&bad), None);
        }
        assert_eq!(xsdt_address(&bytes[..20]), None);
    }
}
