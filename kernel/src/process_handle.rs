//! Typed process-handle metadata owned by one process coordinator.
//! The shared registry supplies authority; a target key still needs a live-slot
//! incarnation check by the lifecycle coordinator before any process operation.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::capability::{HandleKind, HandleTable};

pub const CAPACITY: usize = genos_abi::USER_PROCESS_HANDLE_CAPACITY as usize;
const TAG: u64 = 0xd1 << 56;
const GENERATION_MAX: u64 = (1u64 << 48) - 1;
const RIGHT_USE: u64 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProcessKey {
    pub slot: u8,
    pub incarnation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProcessCapability {
    handle: u64,
    pub target: ProcessKey,
}

impl ProcessCapability {
    /// Resolve only the original child of this exact owner. Either slot may
    /// have been recycled since the registry issued the handle.
    pub fn matches_child(
        &self,
        owner: ProcessKey,
        child: ProcessKey,
        parent: Option<ProcessKey>,
    ) -> bool {
        self.target == child && child.slot != owner.slot && parent == Some(owner)
    }
}

/// One boot-lifetime sequence shared by all process owners. Never reset it on
/// close, failed registration or owner cleanup: consumed generations stay spent.
pub struct GenerationSequence {
    next: AtomicU64,
}

impl GenerationSequence {
    pub const fn new() -> Self {
        Self {
            next: AtomicU64::new(1),
        }
    }

    fn allocate(&self) -> Option<u64> {
        let generation = self
            .next
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current < GENERATION_MAX).then_some(current + 1)
            })
            .ok()?;
        if generation == 0 || generation > GENERATION_MAX {
            return None;
        }
        Some(generation)
    }
}

impl Default for GenerationSequence {
    fn default() -> Self {
        Self::new()
    }
}

pub struct ProcessHandles {
    entries: [Option<ProcessCapability>; CAPACITY],
    limit: usize,
}

impl ProcessHandles {
    pub const fn new() -> Self {
        Self {
            entries: [None; CAPACITY],
            limit: CAPACITY,
        }
    }

    /// Publish metadata only after registration succeeds. Failure preserves both
    /// tables, but registration failure intentionally consumes a generation.
    pub fn allocate<const H: usize>(
        &mut self,
        target: ProcessKey,
        generations: &GenerationSequence,
        handles: &mut HandleTable<H>,
    ) -> Option<u64> {
        if !self.has_capacity() {
            return None;
        }
        let slot = self.entries.iter().position(Option::is_none)?;
        let generation = generations.allocate()?;
        let handle = TAG | (generation << 8) | (slot as u64 + 1);
        if !handles.register(handle, HandleKind::Process, RIGHT_USE) {
            return None;
        }
        self.entries[slot] = Some(ProcessCapability { handle, target });
        Some(handle)
    }

    pub fn get<const H: usize>(
        &self,
        handle: u64,
        handles: &HandleTable<H>,
    ) -> Option<ProcessCapability> {
        if handle & (0xff << 56) != TAG || !handles.allows(handle, HandleKind::Process, RIGHT_USE) {
            return None;
        }
        self.entries
            .iter()
            .flatten()
            .find(|capability| capability.handle == handle)
            .copied()
    }

    /// Failed revocation leaves the metadata intact for invariant diagnosis.
    pub fn close<const H: usize>(&mut self, handle: u64, handles: &mut HandleTable<H>) -> bool {
        let Some(slot) = self
            .entries
            .iter()
            .position(|entry| entry.is_some_and(|capability| capability.handle == handle))
        else {
            return false;
        };
        if !handles.unregister(handle, HandleKind::Process) {
            return false;
        }
        self.entries[slot] = None;
        true
    }

    /// Drop metadata after the coordinator revokes the owner's shared registry.
    pub fn clear(&mut self) {
        self.entries = [None; CAPACITY];
    }

    pub fn len(&self) -> usize {
        self.entries.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn has_capacity(&self) -> bool {
        self.len() < self.limit
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Lowering the admission quota never revokes occupied child records.
    /// Zero disables new children while existing records remain independently
    /// authorized. Cleanup preserves policy; a new owner receives the default.
    pub fn set_limit(&mut self, limit: usize) -> bool {
        if limit > CAPACITY || limit < self.len() {
            return false;
        }
        self.limit = limit;
        true
    }

    /// Checks this subsystem's entries; the coordinator checks the total count
    /// against all other resource owners to detect untracked registry entries.
    pub fn registry_is_consistent<const H: usize>(&self, handles: &HandleTable<H>) -> bool {
        !self.entries.iter().flatten().any(|capability| {
            !handles.allows(capability.handle, HandleKind::Process, RIGHT_USE)
                || handles.allows(capability.handle, HandleKind::Lifecycle, RIGHT_USE)
        })
    }
}

impl Default for ProcessHandles {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: ProcessKey = ProcessKey {
        slot: 2,
        incarnation: 77,
    };

    #[test]
    fn control_requires_the_original_parent_and_child_instances() {
        let owner = ProcessKey {
            slot: 1,
            incarnation: 10,
        };
        let capability = ProcessCapability {
            handle: 1,
            target: TARGET,
        };
        assert!(capability.matches_child(owner, TARGET, Some(owner)));
        assert!(!capability.matches_child(owner, TARGET, None));
        assert!(!capability.matches_child(
            owner,
            TARGET,
            Some(ProcessKey {
                incarnation: 11,
                ..owner
            })
        ));
        assert!(!capability.matches_child(
            owner,
            ProcessKey {
                incarnation: 78,
                ..TARGET
            },
            Some(owner)
        ));
        assert!(!capability.matches_child(TARGET, TARGET, Some(TARGET)));
    }

    #[test]
    fn runtime_quota_exhaustion_shrink_reuse_and_cleanup() {
        let generations = GenerationSequence::new();
        let mut entries = ProcessHandles::new();
        let mut handles = HandleTable::<20>::new();
        assert_eq!(entries.limit(), CAPACITY);
        assert!(!entries.set_limit(usize::MAX));
        assert!(!entries.set_limit(CAPACITY + 1));
        assert!(entries.set_limit(0));
        assert!(!entries.has_capacity());
        assert_eq!(entries.allocate(TARGET, &generations, &mut handles), None);
        assert!(handles.is_empty());
        assert!(entries.set_limit(1));
        let first = entries
            .allocate(TARGET, &generations, &mut handles)
            .unwrap();
        assert!(!entries.set_limit(0));
        assert_eq!(entries.limit(), 1);
        assert_eq!(entries.allocate(TARGET, &generations, &mut handles), None);
        assert!(entries.close(first, &mut handles));
        let second = entries
            .allocate(TARGET, &generations, &mut handles)
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(entries.get(first, &handles), None);
        assert!(entries.set_limit(CAPACITY));
        while entries.has_capacity() {
            entries
                .allocate(TARGET, &generations, &mut handles)
                .unwrap();
        }
        assert_eq!(entries.len(), CAPACITY);
        assert!(!entries.set_limit(CAPACITY - 1));
        handles.clear();
        entries.clear();
        assert_eq!(entries.limit(), CAPACITY);
        assert!(entries.set_limit(0));
        entries.clear();
        assert_eq!(entries.limit(), 0);
        assert!(!entries.has_capacity());
        assert_eq!(ProcessHandles::new().limit(), CAPACITY);
    }

    #[test]
    fn exact_encoding_target_and_owner_registry_are_preserved() {
        let generations = GenerationSequence::new();
        let mut entries = ProcessHandles::new();
        let mut handles = HandleTable::<20>::new();
        let other = HandleTable::<20>::new();
        let handle = entries
            .allocate(TARGET, &generations, &mut handles)
            .unwrap();
        assert_eq!(handle, TAG | (1 << 8) | 1);
        assert_eq!(entries.get(handle, &handles).unwrap().target, TARGET);
        assert_eq!(entries.get(handle, &other), None);
        assert_eq!(ProcessHandles::new().get(handle, &handles), None);
        assert!(entries.registry_is_consistent(&handles));
        let mut other_entries = ProcessHandles::new();
        let mut other_handles = HandleTable::<20>::new();
        let other_handle = other_entries
            .allocate(TARGET, &generations, &mut other_handles)
            .unwrap();
        assert_eq!(other_handle, TAG | (2 << 8) | 1);
        assert_eq!(entries.get(other_handle, &handles), None);
        assert_eq!(other_entries.get(handle, &other_handles), None);
        for forged in core::iter::once(0).chain((0..64).map(|bit| handle ^ (1 << bit))) {
            assert_eq!(entries.get(forged, &handles), None);
            assert!(!entries.close(forged, &mut handles));
        }
        assert_eq!(entries.len(), 1);
        assert_eq!(handles.len(), 1);
    }

    #[test]
    fn metadata_exhaustion_preserves_entries_and_does_not_spend_a_generation() {
        let generations = GenerationSequence::new();
        let mut entries = ProcessHandles::new();
        let mut handles = HandleTable::<20>::new();
        let mut issued = [0; CAPACITY];
        for (slot, handle) in issued.iter_mut().enumerate() {
            *handle = entries
                .allocate(TARGET, &generations, &mut handles)
                .unwrap();
            assert_eq!(*handle, TAG | ((slot as u64 + 1) << 8) | (slot as u64 + 1));
        }
        assert!(!entries.has_capacity());
        assert_eq!(entries.allocate(TARGET, &generations, &mut handles), None);
        assert_eq!(
            generations.next.load(Ordering::Acquire),
            CAPACITY as u64 + 1
        );
        assert_eq!(handles.len(), CAPACITY);
        for handle in issued {
            assert_eq!(entries.get(handle, &handles).unwrap().target, TARGET);
        }
        assert!(entries.registry_is_consistent(&handles));
    }

    #[test]
    fn registry_exhaustion_or_collision_publishes_nothing_and_spends_generation() {
        let generations = GenerationSequence::new();
        let mut entries = ProcessHandles::new();
        let mut empty = HandleTable::<0>::new();
        assert_eq!(entries.allocate(TARGET, &generations, &mut empty), None);
        assert!(entries.is_empty());
        assert_eq!(generations.next.load(Ordering::Acquire), 2);
        let mut handles = HandleTable::<2>::new();
        let collision = TAG | (2 << 8) | 1;
        assert!(handles.register(collision, HandleKind::File, RIGHT_USE));
        assert!(handles.has_capacity());
        assert_eq!(entries.allocate(TARGET, &generations, &mut handles), None);
        assert!(entries.is_empty());
        assert!(handles.allows(collision, HandleKind::File, RIGHT_USE));
        assert_eq!(entries.get(collision, &handles), None);
        assert!(handles.unregister(collision, HandleKind::File));
        let handle = entries
            .allocate(TARGET, &generations, &mut handles)
            .unwrap();
        assert_eq!(handle, TAG | (3 << 8) | 1);
    }

    #[test]
    fn wrong_kind_rights_or_external_revocation_cannot_resolve_or_close_metadata() {
        let generations = GenerationSequence::new();
        let mut entries = ProcessHandles::new();
        let mut handles = HandleTable::<1>::new();
        let handle = entries
            .allocate(TARGET, &generations, &mut handles)
            .unwrap();
        assert!(handles.unregister(handle, HandleKind::Process));
        assert_eq!(entries.get(handle, &handles), None);
        assert!(!entries.close(handle, &mut handles));
        assert_eq!(entries.len(), 1);
        assert!(!entries.registry_is_consistent(&handles));
        for kind in [HandleKind::File, HandleKind::Lifecycle, HandleKind::Socket] {
            assert!(handles.register(handle, kind, RIGHT_USE));
            assert_eq!(entries.get(handle, &handles), None);
            assert!(!entries.close(handle, &mut handles));
            assert!(handles.allows(handle, kind, RIGHT_USE));
            assert!(handles.unregister(handle, kind));
        }
        assert!(handles.register(handle, HandleKind::Process, 0));
        assert_eq!(entries.get(handle, &handles), None);
        assert!(!entries.registry_is_consistent(&handles));
    }

    #[test]
    fn close_reuse_and_owner_cleanup_never_reissue_old_authority() {
        let generations = GenerationSequence::new();
        let mut entries = ProcessHandles::new();
        let mut handles = HandleTable::<20>::new();
        assert!(handles.register(1, HandleKind::Console, RIGHT_USE));
        let first = entries
            .allocate(TARGET, &generations, &mut handles)
            .unwrap();
        assert!(entries.close(first, &mut handles));
        assert!(!entries.close(first, &mut handles));
        assert!(entries.is_empty());
        assert!(!handles.allows(first, HandleKind::Process, RIGHT_USE));
        assert!(handles.allows(1, HandleKind::Console, RIGHT_USE));
        let reused = ProcessKey {
            incarnation: 78,
            ..TARGET
        };
        let second = entries
            .allocate(reused, &generations, &mut handles)
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(entries.get(first, &handles), None);
        assert_eq!(entries.get(second, &handles).unwrap().target, reused);
        handles.clear();
        entries.clear();
        assert!(entries.is_empty());
        assert!(entries.has_capacity());
        assert!(entries.registry_is_consistent(&handles));
        assert!(handles.is_empty());
        let mut next_owner = ProcessHandles::new();
        let third = next_owner
            .allocate(TARGET, &generations, &mut handles)
            .unwrap();
        assert_eq!(third, TAG | (3 << 8) | 1);
        for stale in [first, second] {
            assert_eq!(next_owner.get(stale, &handles), None);
        }
        assert_eq!(entries.get(third, &handles), None);
    }

    #[test]
    fn shared_generation_exhaustion_is_sticky_and_existing_handles_still_close() {
        let generations = GenerationSequence {
            next: AtomicU64::new(GENERATION_MAX - 1),
        };
        let mut a = ProcessHandles::new();
        let mut b = ProcessHandles::new();
        let mut handles_a = HandleTable::<20>::new();
        let mut handles_b = HandleTable::<20>::new();
        let last = a.allocate(TARGET, &generations, &mut handles_a).unwrap();
        assert_eq!(last, TAG | ((GENERATION_MAX - 1) << 8) | 1);
        for _ in 0..3 {
            assert_eq!(b.allocate(TARGET, &generations, &mut handles_b), None);
            assert_eq!(generations.next.load(Ordering::Acquire), GENERATION_MAX);
            assert!(b.is_empty());
            assert!(handles_b.is_empty());
            assert_eq!(a.get(last, &handles_a).unwrap().target, TARGET);
        }
        assert!(a.close(last, &mut handles_a));
        assert_eq!(a.allocate(TARGET, &generations, &mut handles_a), None);
        assert!(a.is_empty());
        assert!(handles_a.is_empty());
    }
}
