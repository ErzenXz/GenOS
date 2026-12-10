//! Per-process authority for a bounded anonymous writable, non-executable arena.
//!
//! One process coordinator owns each `Heap` and serializes it with its backend.
//! The production backend must use that process's inactive root under IRQ
//! exclusion. The arena shares the image's initial page table: mapping failure
//! and leaf retirement must not leave newly allocated tables behind. Process
//! exit destroys the entire address space before discarding this metadata.

pub const PAGE_SIZE: u64 = 4096;
pub const BASE: u64 = crate::native_image::USER_BASE + 0x10000;
pub const PAGE_CAPACITY: usize = 32;

const _: () = assert!(PAGE_CAPACITY as u64 == genos_abi::USER_HEAP_PAGE_CAPACITY);
const _: () = assert!(PAGE_SIZE == genos_abi::USER_PAGE_SIZE);
const _: () = assert!(BASE >= crate::native_image::USER_STACK_TOP);
const _: () = assert!(BASE >> 21 == crate::native_image::USER_DATA >> 21);
const _: () = assert!((BASE + PAGE_CAPACITY as u64 * PAGE_SIZE - 1) >> 21 == BASE >> 21);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidArgument,
    Unavailable,
}

/// Adapter bound to one process's address space for the entire operation.
pub trait Backend {
    /// Publish one zeroed RW/NX leaf, or leave its address and resources unchanged.
    #[allow(clippy::result_unit_err)]
    fn map_page(&mut self, address: u64) -> Result<(), ()>;

    /// Retire an owned leaf and all its translations before releasing its frame.
    ///
    /// Every address comes from a successful `map_page` on this same backend and
    /// has not subsequently been unmapped. The coordinator must prevent other
    /// mapping mutation and root retirement while the heap remains usable. A
    /// backend invariant violation is fatal; a recoverable partial unmap is not
    /// supported. The method also rolls back unpublished map transactions.
    fn unmap_page(&mut self, address: u64);
}

pub struct Heap {
    owned: u32,
    limit: usize,
}

impl Heap {
    pub const fn new() -> Self {
        Self {
            owned: 0,
            limit: PAGE_CAPACITY,
        }
    }

    /// Attenuate the continuing leaf budget after image/stack admission.
    /// Invalid reductions leave both the limit and live mappings unchanged.
    pub fn set_limit(&mut self, limit: usize) -> bool {
        if limit > self.limit || limit < self.mapped_pages() as usize {
            return false;
        }
        self.limit = limit;
        true
    }

    pub const fn mapped_pages(&self) -> u64 {
        self.owned.count_ones() as u64
    }

    pub fn map(&mut self, pages: u64, backend: &mut impl Backend) -> Result<u64, Error> {
        let pages = page_count(pages)?;
        if pages > self.limit - self.mapped_pages() as usize {
            return Err(Error::Unavailable);
        }
        let start = (0..=PAGE_CAPACITY - pages)
            .find(|&start| self.owned & mask(start, pages) == 0)
            .ok_or(Error::Unavailable)?;
        for offset in 0..pages {
            if backend.map_page(address(start + offset)).is_err() {
                for previous in (0..offset).rev() {
                    backend.unmap_page(address(start + previous));
                }
                return Err(Error::Unavailable);
            }
        }
        self.owned |= mask(start, pages);
        Ok(address(start))
    }

    pub fn unmap(
        &mut self,
        address: u64,
        pages: u64,
        backend: &mut impl Backend,
    ) -> Result<(), Error> {
        let pages = page_count(pages)?;
        let offset = address.checked_sub(BASE).ok_or(Error::InvalidArgument)?;
        if !offset.is_multiple_of(PAGE_SIZE) || offset / PAGE_SIZE >= PAGE_CAPACITY as u64 {
            return Err(Error::InvalidArgument);
        }
        let start = (offset / PAGE_SIZE) as usize;
        if pages > PAGE_CAPACITY - start {
            return Err(Error::InvalidArgument);
        }
        let owned = mask(start, pages);
        if self.owned & owned != owned {
            return Err(Error::InvalidArgument);
        }
        for page in start..start + pages {
            backend.unmap_page(BASE + page as u64 * PAGE_SIZE);
        }
        self.owned &= !owned;
        Ok(())
    }
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

fn page_count(pages: u64) -> Result<usize, Error> {
    if pages == 0 || pages > PAGE_CAPACITY as u64 {
        Err(Error::InvalidArgument)
    } else {
        Ok(pages as usize)
    }
}

fn address(page: usize) -> u64 {
    BASE + page as u64 * PAGE_SIZE
}

fn mask(start: usize, pages: usize) -> u32 {
    (((1u64 << pages) - 1) << start) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[derive(Default)]
    struct Memory {
        mapped: u32,
        attempts: usize,
        fail_at: Option<usize>,
        retired: Vec<u64>,
    }

    impl Backend for Memory {
        fn map_page(&mut self, address: u64) -> Result<(), ()> {
            let attempt = self.attempts;
            self.attempts += 1;
            if self.fail_at == Some(attempt) {
                return Err(());
            }
            let bit = 1 << ((address - BASE) / PAGE_SIZE);
            assert_eq!(self.mapped & bit, 0);
            self.mapped |= bit;
            Ok(())
        }

        fn unmap_page(&mut self, address: u64) {
            let bit = 1 << ((address - BASE) / PAGE_SIZE);
            assert_ne!(self.mapped & bit, 0);
            self.mapped &= !bit;
            self.retired.push(address);
        }
    }

    #[test]
    fn continuing_limit_denies_before_backend_and_reclaims_after_unmap() {
        let mut heap = Heap::new();
        let mut memory = Memory::default();
        assert!(!heap.set_limit(PAGE_CAPACITY + 1));
        assert!(heap.set_limit(2));
        assert!(!heap.set_limit(3));
        assert_eq!(heap.map(3, &mut memory), Err(Error::Unavailable));
        assert_eq!(memory.attempts, 0);
        assert_eq!(heap.map(2, &mut memory), Ok(BASE));
        assert!(!heap.set_limit(1));
        assert_eq!(heap.map(1, &mut memory), Err(Error::Unavailable));
        assert_eq!(memory.attempts, 2);
        assert_eq!(heap.unmap(BASE, 2, &mut memory), Ok(()));
        assert_eq!(heap.map(3, &mut memory), Err(Error::Unavailable));
        assert_eq!(heap.map(2, &mut memory), Ok(BASE));
        assert_eq!(heap.unmap(BASE, 2, &mut memory), Ok(()));
        assert!(heap.set_limit(0));
        assert_eq!(heap.map(1, &mut memory), Err(Error::Unavailable));
        assert_eq!(memory.mapped, 0);
        assert_eq!(memory.attempts, 4);
        assert_eq!(Heap::new().map(3, &mut memory), Ok(BASE));
    }

    #[test]
    fn first_fit_partial_unmap_and_reuse_preserve_other_pages() {
        let mut heap = Heap::new();
        let mut memory = Memory::default();
        assert_eq!(heap.map(3, &mut memory), Ok(BASE));
        assert_eq!(heap.map(2, &mut memory), Ok(address(3)));
        assert_eq!(heap.unmap(address(1), 1, &mut memory), Ok(()));
        assert_eq!(heap.map(1, &mut memory), Ok(address(1)));
        assert_eq!(heap.mapped_pages(), 5);
        assert_eq!(memory.mapped, 0b11111);
        assert_eq!(heap.unmap(BASE, 5, &mut memory), Ok(()));
        assert_eq!((heap.mapped_pages(), memory.mapped), (0, 0));
    }

    #[test]
    fn every_mapping_failure_rolls_back_in_reverse_without_publishing_authority() {
        for failed in 0..PAGE_CAPACITY {
            let mut heap = Heap::new();
            let mut memory = Memory {
                fail_at: Some(failed),
                ..Memory::default()
            };
            assert_eq!(
                heap.map(PAGE_CAPACITY as u64, &mut memory),
                Err(Error::Unavailable)
            );
            assert_eq!((heap.mapped_pages(), memory.mapped), (0, 0));
            assert_eq!(
                memory.retired,
                (0..failed).rev().map(address).collect::<Vec<_>>()
            );
            assert_eq!(
                heap.unmap(BASE, 1, &mut memory),
                Err(Error::InvalidArgument)
            );
            memory.fail_at = None;
            assert_eq!(heap.map(PAGE_CAPACITY as u64, &mut memory), Ok(BASE));
        }
    }

    #[test]
    fn failed_growth_preserves_preexisting_authority() {
        let mut heap = Heap::new();
        let mut memory = Memory::default();
        assert_eq!(heap.map(2, &mut memory), Ok(BASE));
        memory.fail_at = Some(4);
        assert_eq!(heap.map(5, &mut memory), Err(Error::Unavailable));
        assert_eq!((heap.mapped_pages(), memory.mapped), (2, 0b11));
        assert_eq!(memory.retired, [address(3), address(2)]);
    }

    #[test]
    fn exhaustion_and_fragmentation_never_call_backend() {
        let mut heap = Heap::new();
        let mut memory = Memory::default();
        assert_eq!(heap.map(PAGE_CAPACITY as u64, &mut memory), Ok(BASE));
        assert_eq!(heap.map(1, &mut memory), Err(Error::Unavailable));
        for page in (0..PAGE_CAPACITY).step_by(2) {
            assert_eq!(heap.unmap(address(page), 1, &mut memory), Ok(()));
        }
        assert_eq!(heap.map(2, &mut memory), Err(Error::Unavailable));
        assert_eq!(memory.attempts, PAGE_CAPACITY);
        assert_eq!(heap.mapped_pages(), 16);
        assert_eq!(heap.map(1, &mut memory), Ok(BASE));
    }

    #[test]
    fn invalid_foreign_unowned_and_double_unmap_are_atomic() {
        let mut heap = Heap::new();
        let mut memory = Memory::default();
        assert_eq!(heap.map(2, &mut memory), Ok(BASE));
        for (address, pages) in [
            (BASE, 0),
            (BASE, u64::MAX),
            (0, 1),
            (BASE - PAGE_SIZE, 1),
            (BASE + 1, 1),
            (u64::MAX, 1),
            (super::address(PAGE_CAPACITY), 1),
            (super::address(PAGE_CAPACITY - 1), 2),
            (BASE, 3),
            (super::address(2), 1),
        ] {
            assert_eq!(
                heap.unmap(address, pages, &mut memory),
                Err(Error::InvalidArgument)
            );
            assert_eq!((heap.mapped_pages(), memory.mapped), (2, 0b11));
            assert!(memory.retired.is_empty());
        }
        assert_eq!(heap.unmap(BASE, 2, &mut memory), Ok(()));
        assert_eq!(
            heap.unmap(BASE, 2, &mut memory),
            Err(Error::InvalidArgument)
        );
        assert_eq!(memory.retired.len(), 2);
    }

    #[test]
    fn invalid_map_counts_never_allocate() {
        let mut heap = Heap::new();
        let mut memory = Memory::default();
        for pages in [0, PAGE_CAPACITY as u64 + 1, u64::MAX] {
            assert_eq!(heap.map(pages, &mut memory), Err(Error::InvalidArgument));
        }
        assert_eq!(memory.attempts, 0);
        assert_eq!(heap.mapped_pages(), 0);
    }

    #[test]
    fn separate_process_metadata_cannot_unmap_another_owners_pages() {
        let mut first = Heap::new();
        let mut second = Heap::new();
        let mut first_memory = Memory::default();
        let mut second_memory = Memory::default();
        assert_eq!(first.map(2, &mut first_memory), Ok(BASE));
        assert_eq!(
            second.unmap(BASE, 1, &mut second_memory),
            Err(Error::InvalidArgument)
        );
        assert_eq!(second.map(1, &mut second_memory), Ok(BASE));
        assert_eq!(second.unmap(BASE, 1, &mut second_memory), Ok(()));
        assert_eq!((first.mapped_pages(), first_memory.mapped), (2, 0b11));
    }
}
