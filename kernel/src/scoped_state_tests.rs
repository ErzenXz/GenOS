//! Host composition tests for the state held by the scoped hardware adapters.
//! Physical addresses remain identifiers; only an owned host page is scrubbed.

use crate::frame_grant::{Kind, Ledger, Owner};
use crate::input::{InputEvent, KeyEvent, EVENT_QUEUE_CAP};
use crate::input_state::InputState;
use crate::physmem::{scrub_page, FrameAllocator, PAGE_SIZE};
use crate::scoped_cell::{Busy, ScopedCell};
use genos_abi::{MemoryRegion, MemoryRegionKind};

#[test]
fn scoped_input_overflow_denies_reentry_then_drains_and_reuses_capacity() {
    let cell = ScopedCell::new(InputState::new());
    let snapshot = cell
        .try_with(|state| {
            for _ in 0..EVENT_QUEUE_CAP {
                state.accept_byte(1, 0x1e);
            }
            state.accept_byte(1, 0x30);
            assert_eq!(
                cell.try_with(|nested| nested.accept_byte(1, 0x2e)),
                Err(Busy)
            );
            (state.peek(), state.depth(), state.dropped(), state.mouse())
        })
        .unwrap();
    assert_eq!(snapshot.0, Some(InputEvent::Key(KeyEvent::Char(b'a'))));
    assert_eq!((snapshot.1, snapshot.2), (EVENT_QUEUE_CAP, 1));
    cell.try_with(|state| {
        for _ in 0..EVENT_QUEUE_CAP - 1 {
            assert_eq!(state.pop(), Some(InputEvent::Key(KeyEvent::Char(b'a'))));
        }
        assert_eq!(state.pop(), Some(InputEvent::Key(KeyEvent::Char(b'b'))));
        assert_eq!(state.pop(), None);
        for _ in 0..EVENT_QUEUE_CAP {
            state.accept_byte(1, 0x2e);
        }
        assert_eq!((state.depth(), state.dropped()), (EVENT_QUEUE_CAP, 1));
        for _ in 0..EVENT_QUEUE_CAP {
            assert_eq!(state.pop(), Some(InputEvent::Key(KeyEvent::Char(b'c'))));
        }
        assert_eq!(state.pop(), None);
        state.configure_pointer(1, 1);
    })
    .unwrap();
    // These owned observations remain valid after later mutations and scopes.
    assert_eq!((snapshot.1, snapshot.2), (EVENT_QUEUE_CAP, 1));
    assert_ne!(snapshot.3, cell.try_with(|state| state.mouse()).unwrap());
}

#[test]
fn scoped_memory_denial_scrub_cleanup_and_reuse_preserve_grant_identity() {
    let cell = ScopedCell::new((FrameAllocator::<1>::new(), Ledger::<1>::new()));
    let mut bytes = [0xa5; PAGE_SIZE as usize];
    let (old, owner, snapshot) = cell
        .try_with(|(bitmap, ledger)| {
            assert!(bitmap.add_region(MemoryRegion {
                start: PAGE_SIZE,
                size: PAGE_SIZE * 2,
                kind: MemoryRegionKind::Usable,
            }));
            let owner = ledger.new_owner().unwrap();
            let grant = ledger
                .allocate(owner, Kind::User, || bitmap.alloc_frame())
                .unwrap();
            let snapshot = bitmap.stats();
            assert!(ledger
                .allocate(Owner::KERNEL, Kind::Table, || panic!(
                    "full ledger allocated"
                ))
                .is_none());
            assert_eq!(bitmap.stats(), snapshot);
            assert_eq!(
                cell.try_with(|_| panic!("reentry accessed memory state")),
                Err::<(), _>(Busy)
            );
            assert!(ledger.bind(grant, owner, 0x4000));
            assert!(!ledger.release(grant, |_| panic!("mapped grant reached scrub")));
            assert_eq!(bytes, [0xa5; PAGE_SIZE as usize]);
            assert_eq!(ledger.retire(owner, grant.address(), 0x4000), Some(grant));
            assert!(!ledger.release(grant, |address| bitmap.free_frame_with(address, |_| false)));
            assert!(ledger.is_live(grant));
            assert!(
                ledger.is_consistent(bitmap.stats().live, |address| bitmap.contains_live(address))
            );
            assert_eq!(bytes, [0xa5; PAGE_SIZE as usize]);
            assert!(
                ledger.release(grant, |address| bitmap.free_frame_with(address, |_| {
                    scrub_page(&mut bytes);
                    true
                }))
            );
            assert_eq!(bytes, [0; PAGE_SIZE as usize]);
            (grant, owner, snapshot)
        })
        .unwrap();
    cell.try_with(|(bitmap, ledger)| {
        let fresh = ledger
            .allocate(owner, Kind::User, || bitmap.alloc_frame())
            .unwrap();
        assert_eq!(old.address(), fresh.address());
        assert_ne!(old, fresh);
        bytes.fill(0x5a);
        assert!(!ledger.release(old, |_| panic!("stale identity reached scrub")));
        assert_eq!(bytes, [0x5a; PAGE_SIZE as usize]);
        assert_eq!(
            (snapshot.live, snapshot.allocations, snapshot.releases),
            (1, 1, 0)
        );
        assert!(
            ledger.release(fresh, |address| bitmap.free_frame_with(address, |_| {
                scrub_page(&mut bytes);
                true
            }))
        );
        assert_eq!(bytes, [0; PAGE_SIZE as usize]);
        assert_eq!((ledger.live(), bitmap.stats().live), (0, 0));
        assert!(bitmap.is_consistent());
        assert!(ledger.is_consistent(0, |_| false));
        assert!(!ledger.release(fresh, |_| panic!("double release reached scrub")));
    })
    .unwrap();
}

#[test]
fn scoped_memory_physical_exhaustion_leaves_no_phantom_ledger_entry() {
    let cell = ScopedCell::new((FrameAllocator::<1>::new(), Ledger::<2>::new()));
    let grant = cell
        .try_with(|(bitmap, ledger)| {
            assert!(bitmap.add_region(MemoryRegion {
                start: PAGE_SIZE,
                size: PAGE_SIZE,
                kind: MemoryRegionKind::Usable,
            }));
            let grant = ledger
                .allocate(Owner::KERNEL, Kind::Table, || bitmap.alloc_frame())
                .unwrap();
            assert!(ledger
                .allocate(Owner::KERNEL, Kind::Table, || bitmap.alloc_frame())
                .is_none());
            assert_eq!((ledger.live(), bitmap.stats().live), (1, 1));
            assert_eq!(bitmap.stats().allocation_failures, 1);
            assert!(ledger.is_consistent(1, |address| bitmap.contains_live(address)));
            grant
        })
        .unwrap();
    cell.try_with(|(bitmap, ledger)| {
        assert!(ledger.release(grant, |address| bitmap.free_frame(address)));
        let reused = ledger
            .allocate(Owner::KERNEL, Kind::Table, || bitmap.alloc_frame())
            .unwrap();
        assert_eq!(reused.address(), grant.address());
        assert_ne!(reused, grant);
        assert!(ledger.release(reused, |address| bitmap.free_frame(address)));
        assert!(bitmap.is_consistent());
        assert!(ledger.is_consistent(0, |_| false));
    })
    .unwrap();
}
