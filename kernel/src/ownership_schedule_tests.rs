//! F6.4 host schedules over production ownership/copy/stream state machines.
//! The adapter uses the real bitmap and grant ledger; it does not install PTEs,
//! dereference userspace pointers, or establish hardware translation retirement.
use crate::{
    capability::HandleTable,
    frame_grant::{Grant, Kind, Ledger, Owner},
    physmem::{FrameAllocator, PAGE_SIZE},
    stream::{Readiness, StreamError, StreamPool},
    user_copy::Plan,
    user_heap::{self, Backend, Heap, BASE, PAGE_CAPACITY},
};
use genos_abi::{MemoryRegion, MemoryRegionKind};

fn next(state: &mut u64) -> u64 {
    // splitmix64-v1: wrapping is part of the reproducible schedule format.
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut value = *state;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

#[derive(Clone, Copy, Debug)]
enum Boundary {
    BeforeAllocation,
    AfterAllocation,
    AfterBinding,
}

struct Memory {
    bitmap: FrameAllocator<1>,
    ledger: Ledger<128>,
    owner: Owner,
    mappings: [Option<Grant>; PAGE_CAPACITY],
    fault: Option<(usize, Boundary)>,
    attempts: usize,
}

impl Memory {
    fn new(frames: u64) -> Self {
        let mut bitmap = FrameAllocator::new();
        assert!(bitmap.add_region(MemoryRegion {
            start: PAGE_SIZE,
            size: frames * PAGE_SIZE,
            kind: MemoryRegionKind::Usable,
        }));
        let mut ledger = Ledger::new();
        let owner = ledger.new_owner().unwrap();
        Self {
            bitmap,
            ledger,
            owner,
            mappings: [None; PAGE_CAPACITY],
            fault: None,
            attempts: 0,
        }
    }

    fn check(&self, expected: u64) {
        assert!(self.bitmap.is_consistent());
        assert!(self
            .ledger
            .is_consistent(self.bitmap.stats().live, |address| {
                self.bitmap.contains_live(address)
            }));
        assert_eq!(self.bitmap.stats().live, expected);
        assert_eq!(self.ledger.owner_frames(self.owner), expected as usize);
        assert_eq!(self.mappings.iter().flatten().count(), expected as usize);
    }

    fn release(&mut self, grant: Grant) {
        assert!(self
            .ledger
            .release(grant, |address| self.bitmap.free_frame(address)));
        // A copied grant cannot release a reused slot or reach the bitmap.
        assert!(!self.ledger.release(grant, |_| panic!("stale release")));
    }
}

impl Backend for Memory {
    fn map_page(&mut self, address: u64) -> Result<(), ()> {
        let boundary = self
            .fault
            .filter(|(operation, _)| *operation == self.attempts)
            .map(|(_, boundary)| boundary);
        self.attempts += 1;
        if matches!(boundary, Some(Boundary::BeforeAllocation)) {
            return Err(());
        }
        let grant = self
            .ledger
            .allocate(self.owner, Kind::User, || self.bitmap.alloc_frame())
            .ok_or(())?;
        if matches!(boundary, Some(Boundary::AfterAllocation)) {
            self.release(grant);
            return Err(());
        }
        assert!(self.ledger.bind(grant, self.owner, address));
        let index = ((address - BASE) / PAGE_SIZE) as usize;
        assert!(self.mappings[index].replace(grant).is_none());
        if matches!(boundary, Some(Boundary::AfterBinding)) {
            self.unmap_page(address);
            return Err(());
        }
        Ok(())
    }

    fn unmap_page(&mut self, address: u64) {
        let index = ((address - BASE) / PAGE_SIZE) as usize;
        let grant = self.mappings[index].take().unwrap();
        assert_eq!(
            self.ledger.retire(self.owner, grant.address(), address),
            Some(grant)
        );
        self.release(grant);
    }
}

fn stream_faults(seed: u64) {
    let mut state = seed;
    let mut streams = StreamPool::<1, 16>::new();
    let mut registry = HandleTable::<2>::new();
    // Admission failure after registering the reader must roll it back twice.
    let mut too_small = HandleTable::<1>::new();
    for _ in 0..2 {
        assert_eq!(
            streams.create_local(1, &mut too_small),
            Err(StreamError::Exhausted)
        );
        assert!(too_small.is_empty());
        assert_eq!(streams.live_streams(), 0);
    }
    let (read, write) = streams.create_local(1, &mut registry).unwrap();
    assert_eq!(
        streams.create_local(1, &mut registry),
        Err(StreamError::Exhausted)
    );
    assert_eq!(registry.len(), 2);
    assert_eq!(streams.live_streams(), 1);
    let canceled = streams.wait(&registry, 1, read).unwrap();
    assert_eq!(streams.poll(&registry, canceled), Ok(Readiness::Pending));
    assert!(streams.cancel(&registry, canceled));
    assert!(!streams.cancel(&registry, canceled));
    let mut wait = streams.wait(&registry, 1, read).unwrap();
    assert_eq!(
        streams.poll(&registry, canceled),
        Err(StreamError::InvalidWait)
    );
    assert_eq!(streams.wait(&registry, 1, read), Err(StreamError::Busy));

    let payload = next(&mut state).to_le_bytes();
    assert_eq!(streams.write(&registry, 1, write, &payload), Ok(8));
    // Resolve a two-page destination only after StreamPool checked authority.
    // Two failed recovery copies must offer the exact same queued bytes.
    let plan = Plan::new(crate::user_copy::USER_BASE + PAGE_SIZE - 4, 8).unwrap();
    for retry in 0..2 {
        let failed_page = (next(&mut state) % 2) as usize;
        let mut visited = 0;
        let mut destination = [0xa5; 8];
        assert_eq!(
            streams.read_copy(&registry, 1, read, 8, |bytes| {
                assert_eq!(bytes, payload);
                let resolved = plan.resolve(|page| {
                    let index = visited;
                    visited += 1;
                    (index != failed_page).then_some(page - crate::user_copy::USER_BASE + PAGE_SIZE)
                });
                if resolved.is_none() {
                    return false;
                }
                destination.copy_from_slice(bytes);
                true
            }),
            Err(StreamError::CopyFailed),
            "seed={seed} retry={retry} failed_page={failed_page}"
        );
        assert_eq!(destination, [0xa5; 8]);
        assert_eq!(visited, failed_page + 1);
        // Cancel/rearm either before or after the first failed copy. Old tokens
        // cannot cancel the new request even though the handle remains live.
        if retry == (seed & 1) {
            let old = wait;
            assert!(streams.cancel(&registry, old));
            wait = streams.wait(&registry, 1, read).unwrap();
            assert!(!streams.cancel(&registry, old));
        }
    }
    assert_eq!(streams.poll(&registry, wait), Ok(Readiness::Ready));
    assert!(!streams.cancel(&registry, wait));
    // Wrong owner/type must not even enter the copy callback.
    for (owner, handle) in [(2, read), (1, write)] {
        assert_eq!(
            streams.read_copy(&registry, owner, handle, 8, |_| panic!("denied copy")),
            Err(StreamError::InvalidHandle)
        );
    }
    let mut output = [0; 8];
    assert_eq!(
        streams.read_copy(&registry, 1, read, 8, |bytes| {
            assert_eq!(
                plan.resolve(|page| Some(page - crate::user_copy::USER_BASE + PAGE_SIZE)),
                Some([PAGE_SIZE * 2 - 4, PAGE_SIZE * 2])
            );
            output.copy_from_slice(bytes);
            true
        }),
        Ok(8)
    );
    assert_eq!(output, payload);
    assert_eq!(
        streams.read(&registry, 1, read, &mut output),
        Err(StreamError::WouldBlock)
    );
    let terminal = streams.wait(&registry, 1, read).unwrap();
    streams.close_owner(&mut registry, 1);
    assert!(registry.is_empty());
    assert_eq!(streams.live_streams(), 0);
    assert_eq!(streams.poll(&registry, terminal), Ok(Readiness::Closed));
    let (new_read, _) = streams.create_local(1, &mut registry).unwrap();
    assert_ne!(new_read, read);
    assert!(!streams.cancel(&registry, terminal));
    streams.close_owner(&mut registry, 1);
    assert!(registry.is_empty());
    assert_eq!(streams.live_streams(), 0);
}

#[test]
fn ownership_schedule_generator_has_retained_vectors() {
    let mut state = 0;
    assert_eq!(next(&mut state), 0xe220a8397b1dcdaf);
    assert_eq!(next(&mut state), 0x6e789e6aa1b965f4);
    assert_eq!(next(&mut state), 0x06c45d188009454f);
}

#[test]
fn seeded_allocation_copy_and_cancellation_recovery_fails_again() {
    let seeds = [0, 1, 2, 7, 31, 63, u64::MAX - 1, u64::MAX];
    for seed in seeds {
        std::println!("OWNERSHIP_SCHEDULE_SEED seed={seed}");
        let mut state = seed;
        for boundary in [
            Boundary::BeforeAllocation,
            Boundary::AfterAllocation,
            Boundary::AfterBinding,
        ] {
            // Every mutation position is covered; seed permutes their order.
            let rotation = (next(&mut state) % 8) as usize;
            for step in 0..8 {
                let cutoff = (step + rotation) % 8;
                let mut memory = Memory::new(32);
                let mut heap = Heap::new();
                assert_eq!(heap.map(1, &mut memory), Ok(BASE));
                let baseline = memory.mappings[0].unwrap();
                for retry in 0..2 {
                    memory.fault = Some((memory.attempts + cutoff, boundary));
                    assert_eq!(
                        heap.map(8, &mut memory),
                        Err(user_heap::Error::Unavailable),
                        "seed={seed} boundary={boundary:?} cutoff={cutoff} retry={retry}"
                    );
                    memory.check(1);
                    assert_eq!(heap.mapped_pages(), 1);
                    assert_eq!(memory.mappings[0], Some(baseline));
                    // A different subsystem's failed recovery cannot consume
                    // the surviving mapping or prevent a second map rollback.
                    stream_faults(next(&mut state));
                }
                memory.fault = None;
                assert_eq!(heap.map(31, &mut memory), Ok(BASE + PAGE_SIZE));
                memory.check(32);
                let attempts = memory.attempts;
                assert_eq!(heap.map(1, &mut memory), Err(user_heap::Error::Unavailable));
                assert_eq!(memory.attempts, attempts);
                assert_eq!(heap.unmap(BASE, 32, &mut memory), Ok(()));
                memory.check(0);
                assert_eq!(
                    memory.bitmap.stats().allocations,
                    memory.bitmap.stats().releases
                );
                assert_eq!(heap.mapped_pages(), 0);
            }
        }
    }
    std::println!("OWNERSHIP_SCHEDULES_PASS generator=splitmix64-v1 seeds=0,1,2,7,31,63,18446744073709551614,18446744073709551615 allocation_cases=192 failed_map_attempts=384 stream_cases=384 baseline_frames=0 final_frames=0 final_streams=0");
}

#[test]
fn physical_exhaustion_repeats_then_reuses_all_reclaimed_frames() {
    let mut memory = Memory::new(4);
    let mut heap = Heap::new();
    for _ in 0..2 {
        assert_eq!(heap.map(5, &mut memory), Err(user_heap::Error::Unavailable));
        memory.check(0);
        assert_eq!(heap.mapped_pages(), 0);
    }
    assert_eq!(memory.bitmap.stats().allocation_failures, 2);
    assert_eq!(heap.map(4, &mut memory), Ok(BASE));
    memory.check(4);
    assert_eq!(heap.unmap(BASE, 4, &mut memory), Ok(()));
    memory.check(0);
    assert_eq!(
        memory.bitmap.stats().allocations,
        memory.bitmap.stats().releases
    );
}
