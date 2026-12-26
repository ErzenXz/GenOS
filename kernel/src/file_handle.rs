//! File authority metadata and immutable snapshots owned by one process.
//! The shared registry is authoritative. No coordinator interfaces are
//! available here; the coordinator validates asynchronous request identities.

use crate::{
    capability::{HandleKind, HandleTable},
    console_text::FixedText,
    file_snapshot::FileSnapshots,
    path_policy::paths_equal,
};
use genos_abi::{USER_FILE_KIND_REGULAR, USER_FILE_RIGHTS_MASK, USER_FILE_RIGHT_READ};

pub const CAPACITY: usize = genos_abi::USER_FILE_HANDLE_CAPACITY as usize;
// Bits 8..55 belong to generation; the high byte belongs to PID. Match the
// process-handle reserved terminal generation and never wrap or reset on close.
const GENERATION_MAX: u64 = (1u64 << 48) - 1;

#[derive(Clone, Copy)]
pub struct OpenInfo {
    pub size: u64,
    pub kind: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileCapability {
    pub handle: u64,
    pub path: FixedText,
    pub offset: u64,
    pub size: u64,
    pub kind: u64,
    pub rights: u64,
    pub snapshot: bool,
}

/// Resolved during serialized launch. No snapshot may be converted to a
/// live pathname. The destination gets a fresh cursor and local generation.
pub struct ReadGrant(FileCapability);

impl ReadGrant {
    pub fn install<const H: usize>(
        self,
        files: &mut FileHandles,
        handles: &mut HandleTable<H>,
    ) -> Option<u64> {
        files.allocate(
            self.0.path,
            OpenInfo {
                kind: self.0.kind,
                size: self.0.size,
            },
            USER_FILE_RIGHT_READ,
            None,
            handles,
        )
    }
}

pub struct FileHandles {
    pid: u8,
    entries: [Option<FileCapability>; CAPACITY],
    snapshots: FileSnapshots<CAPACITY>,
    next_generation: u64,
}

impl FileHandles {
    pub const fn new(pid: u8) -> Self {
        Self {
            pid,
            entries: [None; CAPACITY],
            snapshots: FileSnapshots::new(),
            next_generation: 1,
        }
    }

    pub fn grant_read<const H: usize>(
        &self,
        handle: u64,
        registry: &HandleTable<H>,
    ) -> Option<ReadGrant> {
        let file = self.get(handle, USER_FILE_RIGHT_READ, registry)?;
        (file.kind == USER_FILE_KIND_REGULAR
            && !file.snapshot
            && file.rights & USER_FILE_RIGHT_READ != 0)
            .then_some(ReadGrant(*file))
    }

    /// Publish metadata last; failed registry/snapshot admission consumes the
    /// generation but rolls back new authority. Metadata exhaustion spends none.
    pub fn allocate<const H: usize>(
        &mut self,
        path: FixedText,
        info: OpenInfo,
        rights: u64,
        snapshot: Option<&[u8]>,
        handles: &mut HandleTable<H>,
    ) -> Option<u64> {
        if rights == 0 || rights & !USER_FILE_RIGHTS_MASK != 0 {
            return None;
        }
        if snapshot.is_some_and(|bytes| {
            rights != USER_FILE_RIGHT_READ
                || info.kind != USER_FILE_KIND_REGULAR
                || info.size != bytes.len() as u64
        }) {
            return None;
        }
        let slot = self.entries.iter().position(Option::is_none)?;
        let generation = self.next_generation;
        if generation >= GENERATION_MAX {
            return None;
        }
        self.next_generation += 1;
        let handle = ((self.pid as u64) << 56) | (generation << 8) | (slot as u64 + 1);
        if !handles.register(handle, HandleKind::File, rights) {
            return None;
        }
        if snapshot.is_some_and(|bytes| !self.snapshots.insert(handle, bytes, handles)) {
            let revoked = handles.unregister(handle, HandleKind::File);
            assert!(
                revoked,
                "failed snapshot allocation retained file authority"
            );
            return None;
        }
        self.entries[slot] = Some(FileCapability {
            handle,
            path,
            offset: 0,
            size: info.size,
            kind: info.kind,
            rights,
            snapshot: snapshot.is_some(),
        });
        Some(handle)
    }

    /// Metadata is read-only outside this owner, including the authority bits.
    ///
    /// ```compile_fail
    /// use kernel::{file_handle::FileHandles, capability::HandleTable};
    /// fn forge(files: &FileHandles, registry: &HandleTable<20>, handle: u64) {
    ///     files.get(handle, 0, registry).unwrap().rights = u64::MAX;
    /// }
    /// ```
    pub fn get<const H: usize>(
        &self,
        handle: u64,
        required_rights: u64,
        handles: &HandleTable<H>,
    ) -> Option<&FileCapability> {
        if !handles.allows(handle, HandleKind::File, required_rights) {
            return None;
        }
        self.entries.iter().flatten().find(|entry| {
            entry.handle == handle && entry.rights & required_rights == required_rights
        })
    }

    /// The caller has checked the exact pending request and completed copy/I/O.
    /// Only the cursor and observed size change; authority fields stay private.
    pub fn advance<const H: usize>(
        &mut self,
        handle: u64,
        required_rights: u64,
        count: u64,
        handles: &HandleTable<H>,
    ) -> bool {
        if self.get(handle, required_rights, handles).is_none() {
            return false;
        }
        let entry = self
            .entries
            .iter_mut()
            .flatten()
            .find(|entry| entry.handle == handle)
            .unwrap();
        entry.offset = entry.offset.saturating_add(count);
        entry.size = entry.size.max(entry.offset);
        true
    }

    pub fn truncate<const H: usize>(&mut self, handle: u64, handles: &HandleTable<H>) -> bool {
        if self
            .get(handle, genos_abi::USER_FILE_RIGHT_WRITE, handles)
            .is_none()
        {
            return false;
        }
        let entry = self
            .entries
            .iter_mut()
            .flatten()
            .find(|entry| entry.handle == handle)
            .unwrap();
        entry.offset = 0;
        entry.size = 0;
        true
    }

    /// Revoke registry authority before dropping metadata or snapshot bytes.
    /// Failed revocation preserves both for invariant diagnosis.
    pub fn close<const H: usize>(&mut self, handle: u64, handles: &mut HandleTable<H>) -> bool {
        let Some(slot) = self
            .entries
            .iter()
            .position(|entry| entry.is_some_and(|entry| entry.handle == handle))
        else {
            return false;
        };
        if !handles.unregister(handle, HandleKind::File) {
            return false;
        }
        self.entries[slot] = None;
        self.snapshots.remove(handle);
        true
    }

    /// Move/remove invalidate exact case-insensitive paths, never descendants
    /// or prefixes. Retain entries if registry revocation fails and report it.
    pub fn revoke_paths<const H: usize>(
        &mut self,
        paths: &[FixedText],
        handles: &mut HandleTable<H>,
    ) -> bool {
        let mut valid = true;
        for slot in 0..CAPACITY {
            if let Some(entry) = self.entries[slot].filter(|entry| {
                paths
                    .iter()
                    .any(|path| paths_equal(entry.path.as_str(), path.as_str()))
            }) {
                valid &= self.close(entry.handle, handles);
            }
        }
        valid
    }

    pub fn read_snapshot<const H: usize>(
        &self,
        handle: u64,
        offset: u64,
        capacity: u64,
        handles: &HandleTable<H>,
    ) -> Option<&[u8]> {
        self.snapshots.read(handle, offset, capacity, handles)
    }

    /// The coordinator first revokes the owner's shared registry. Consumed
    /// generations stay spent even if this same owner record is reused.
    pub fn clear(&mut self) {
        self.entries = [None; CAPACITY];
        self.snapshots.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = &FileCapability> {
        self.entries.iter().flatten()
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0 && self.snapshots.is_empty()
    }
    /// Pre-admit identity as well as metadata before the coordinator starts a
    /// mutating VFS open. A spent sequence cannot regain capacity on close.
    pub fn has_capacity(&self) -> bool {
        self.next_generation < GENERATION_MAX && self.entries.iter().any(Option::is_none)
    }

    pub fn registry_is_consistent<const H: usize>(&self, handles: &HandleTable<H>) -> bool {
        self.snapshots.len() == self.iter().filter(|entry| entry.snapshot).count()
            && self.iter().all(|entry| {
                let snapshot = self.snapshots.size(entry.handle);
                entry.snapshot == snapshot.is_some()
                    && snapshot.is_none_or(|size| {
                        entry.size == size as u64
                            && entry.kind == USER_FILE_KIND_REGULAR
                            && entry.rights == USER_FILE_RIGHT_READ
                    })
                    && handles.allows(entry.handle, HandleKind::File, entry.rights)
                    && !handles.allows(entry.handle, HandleKind::EndpointSend, 1)
            })
    }

    /// Validation-only malformed metadata fixture; normal kernels cannot mutate
    /// authority fields through this owner. Does not change registry authority.
    #[cfg(feature = "validation-boot")]
    pub fn probe_set_kind(&mut self, handle: u64, kind: u64) {
        self.entries
            .iter_mut()
            .flatten()
            .find(|entry| entry.handle == handle)
            .unwrap()
            .kind = kind;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use genos_abi::{USER_FILE_KIND_DIRECTORY, USER_FILE_RIGHT_WRITE};

    const PATH: FixedText = FixedText::empty();
    const INFO: OpenInfo = OpenInfo {
        size: 3,
        kind: USER_FILE_KIND_REGULAR,
    };

    fn open<const H: usize>(files: &mut FileHandles, registry: &mut HandleTable<H>) -> u64 {
        files
            .allocate(PATH, INFO, USER_FILE_RIGHT_READ, Some(b"abc"), registry)
            .unwrap()
    }

    #[test]
    fn exact_encoding_local_registry_and_every_bit_forgery() {
        let mut files = FileHandles::new(7);
        let mut registry = HandleTable::<20>::new();
        let handle = open(&mut files, &mut registry);
        assert_eq!(handle, (7 << 56) | (1 << 8) | 1);
        let entry = files.get(handle, USER_FILE_RIGHT_READ, &registry).unwrap();
        assert_eq!(
            (
                entry.path,
                entry.offset,
                entry.size,
                entry.kind,
                entry.rights,
                entry.snapshot
            ),
            (
                PATH,
                0,
                3,
                USER_FILE_KIND_REGULAR,
                USER_FILE_RIGHT_READ,
                true
            )
        );
        assert!(files
            .get(handle, USER_FILE_RIGHT_READ, &HandleTable::<20>::new())
            .is_none());
        assert!(FileHandles::new(7)
            .get(handle, USER_FILE_RIGHT_READ, &registry)
            .is_none());
        for bit in 0..64 {
            let forged = handle ^ (1 << bit);
            assert!(files.get(forged, USER_FILE_RIGHT_READ, &registry).is_none());
            assert!(!files.close(forged, &mut registry));
            assert_eq!(files.read_snapshot(forged, 0, 9, &registry), None);
        }
        assert!(files.registry_is_consistent(&registry));
    }

    #[test]
    fn malformed_rights_and_snapshot_metadata_never_publish() {
        let mut files = FileHandles::new(1);
        let mut registry = HandleTable::<20>::new();
        for rights in [0, 1 << 63, USER_FILE_RIGHTS_MASK | 8] {
            assert!(files
                .allocate(PATH, INFO, rights, None, &mut registry)
                .is_none());
        }
        for (info, rights) in [
            (
                OpenInfo {
                    size: 3,
                    kind: USER_FILE_KIND_DIRECTORY,
                },
                USER_FILE_RIGHT_READ,
            ),
            (OpenInfo { size: 2, ..INFO }, USER_FILE_RIGHT_READ),
            (INFO, USER_FILE_RIGHT_WRITE),
            (INFO, USER_FILE_RIGHT_READ | USER_FILE_RIGHT_WRITE),
        ] {
            assert!(files
                .allocate(PATH, info, rights, Some(b"abc"), &mut registry)
                .is_none());
        }
        assert!(files.is_empty() && registry.is_empty());
        assert_eq!(files.next_generation, 1);
        assert_eq!(
            open(&mut files, &mut registry) & 0x00ff_ffff_ffff_ff00,
            1 << 8
        );
    }

    #[test]
    fn metadata_registry_and_snapshot_exhaustion_roll_back_exactly() {
        let mut files = FileHandles::new(1);
        let mut registry = HandleTable::<20>::new();
        for _ in 0..CAPACITY {
            open(&mut files, &mut registry);
        }
        let generation = files.next_generation;
        assert!(files
            .allocate(PATH, INFO, USER_FILE_RIGHT_READ, None, &mut registry)
            .is_none());
        assert_eq!(files.next_generation, generation);
        assert_eq!((files.len(), registry.len()), (CAPACITY, CAPACITY));
        assert!(files.registry_is_consistent(&registry));

        let mut empty = FileHandles::new(2);
        assert!(empty
            .allocate(
                PATH,
                INFO,
                USER_FILE_RIGHT_READ,
                None,
                &mut HandleTable::<0>::new()
            )
            .is_none());
        assert!(empty.is_empty());
        assert_eq!(empty.next_generation, 2);
        let too_large = [0; crate::file_snapshot::SNAPSHOT_BYTES + 1];
        let info = OpenInfo {
            size: too_large.len() as u64,
            ..INFO
        };
        assert!(empty
            .allocate(
                PATH,
                info,
                USER_FILE_RIGHT_READ,
                Some(&too_large),
                &mut registry
            )
            .is_none());
        assert!(empty.is_empty());
        assert_eq!(registry.len(), CAPACITY);
        // Exercise the internal attachment-capacity failure, which cannot arise
        // from a consistent table: rollback still revokes only the new handle.
        let orphan = 0x5555;
        assert!(registry.register(orphan, HandleKind::File, USER_FILE_RIGHT_READ));
        for slot in 0..CAPACITY {
            let h = orphan + slot as u64;
            if slot != 0 {
                assert!(registry.register(h, HandleKind::File, USER_FILE_RIGHT_READ));
            }
            assert!(empty.snapshots.insert(h, b"old", &registry));
        }
        let before = registry.len();
        assert!(empty
            .allocate(
                PATH,
                INFO,
                USER_FILE_RIGHT_READ,
                Some(b"abc"),
                &mut registry
            )
            .is_none());
        assert_eq!(registry.len(), before);
        assert_eq!(empty.len(), 0);
        assert_eq!(empty.snapshots.len(), CAPACITY);
    }

    #[test]
    fn cross_kind_collision_spends_generation_without_revoking_foreign_authority() {
        let mut files = FileHandles::new(0xd1);
        let mut registry = HandleTable::<20>::new();
        let collision = (0xd1 << 56) | (1 << 8) | 1;
        assert!(registry.register(collision, HandleKind::Process, 1));
        assert!(files
            .allocate(PATH, INFO, USER_FILE_RIGHT_READ, None, &mut registry)
            .is_none());
        assert!(registry.allows(collision, HandleKind::Process, 1));
        assert!(files.is_empty());
        assert_eq!(open(&mut files, &mut registry), collision + (1 << 8));
        assert_eq!(registry.len(), 2);
    }

    #[test]
    fn failed_revocation_keeps_metadata_and_snapshot_for_diagnosis() {
        let mut files = FileHandles::new(1);
        let mut registry = HandleTable::<20>::new();
        let handle = open(&mut files, &mut registry);
        assert!(registry.unregister(handle, HandleKind::File));
        assert!(registry.register(handle, HandleKind::Console, USER_FILE_RIGHT_READ));
        assert!(files.get(handle, 0, &registry).is_none());
        assert!(!files.close(handle, &mut registry));
        assert!(!files.revoke_paths(&[PATH], &mut registry));
        assert_eq!((files.len(), files.snapshots.len()), (1, 1));
        assert_eq!(files.read_snapshot(handle, 0, 9, &registry), None);
        assert!(!files.registry_is_consistent(&registry));
        assert!(registry.unregister(handle, HandleKind::Console));
        assert!(registry.register(handle, HandleKind::File, USER_FILE_RIGHT_READ));
        assert_eq!(
            files.read_snapshot(handle, 0, 9, &registry),
            Some(&b"abc"[..])
        );
        assert!(files.close(handle, &mut registry));
        assert!(files.is_empty() && registry.is_empty());
    }

    #[test]
    fn path_revocation_matches_exact_case_insensitive_paths_and_reclaims_slots() {
        let mut files = FileHandles::new(1);
        let mut registry = HandleTable::<20>::new();
        let mut old = [0; CAPACITY];
        for (index, path) in ["/USER/A", "/USER/B", "/USER/AB", "/USER/A/CHILD"]
            .iter()
            .enumerate()
        {
            old[index] = files
                .allocate(
                    FixedText::from_str(path),
                    INFO,
                    USER_FILE_RIGHT_READ,
                    Some(b"abc"),
                    &mut registry,
                )
                .unwrap();
        }
        assert!(files.revoke_paths(
            &[
                FixedText::from_str("/user/a"),
                FixedText::from_str("/USER/B")
            ],
            &mut registry
        ));
        assert_eq!(files.len(), 2);
        for handle in &old[..2] {
            assert!(files.get(*handle, 0, &registry).is_none());
            assert_eq!(files.read_snapshot(*handle, 0, 9, &registry), None);
            assert!(!files.close(*handle, &mut registry));
        }
        for handle in &old[2..] {
            assert!(files
                .get(*handle, USER_FILE_RIGHT_READ, &registry)
                .is_some());
        }
        let new = open(&mut files, &mut registry);
        assert_ne!(old[0], new);
        assert_eq!(old[0] & 0xff, new & 0xff);
        assert!(files.registry_is_consistent(&registry));
    }

    #[test]
    fn owner_cleanup_preserves_generation_and_prevents_stale_sample_reuse() {
        let mut files = FileHandles::new(1);
        let mut registry = HandleTable::<20>::new();
        let old = open(&mut files, &mut registry);
        registry.clear();
        files.clear();
        assert!(files.is_empty());
        assert_eq!(files.read_snapshot(old, 0, 9, &registry), None);
        let new = open(&mut files, &mut registry);
        assert_ne!(old, new);
        assert!(files.get(old, 0, &registry).is_none());
        assert!(files.registry_is_consistent(&registry));
    }

    #[test]
    fn exhausted_generation_never_spills_into_pid_or_restarts_after_cleanup() {
        let mut files = FileHandles::new(7);
        // Retained counterexample: the prior unbounded shift maps this later
        // generation back to the first handle for odd PIDs.
        assert_eq!(
            (7u64 << 56) | (((1u64 << 48) + 1) << 8) | 1,
            (7u64 << 56) | (1 << 8) | 1
        );
        files.next_generation = GENERATION_MAX - 1;
        let mut registry = HandleTable::<20>::new();
        let last = open(&mut files, &mut registry);
        assert_eq!(last >> 56, 7);
        assert_eq!((last >> 8) & GENERATION_MAX, GENERATION_MAX - 1);
        for _ in 0..3 {
            assert!(files
                .allocate(PATH, INFO, USER_FILE_RIGHT_READ, None, &mut registry)
                .is_none());
        }
        assert!(!files.has_capacity());
        assert!(files.close(last, &mut registry));
        registry.clear();
        files.clear();
        assert!(files
            .allocate(PATH, INFO, USER_FILE_RIGHT_READ, None, &mut registry)
            .is_none());
        assert!(files.is_empty() && registry.is_empty());
        assert_eq!(files.next_generation, GENERATION_MAX);
        assert!(!files.has_capacity());
    }

    #[test]
    fn registry_upgrade_cannot_amplify_file_metadata() {
        let mut files = FileHandles::new(11);
        let mut registry = HandleTable::<4>::new();
        let handle = files
            .allocate(PATH, INFO, USER_FILE_RIGHT_READ, None, &mut registry)
            .unwrap();
        assert!(registry.unregister(handle, HandleKind::File));
        assert!(registry.register(handle, HandleKind::File, USER_FILE_RIGHTS_MASK));
        assert!(files
            .get(handle, USER_FILE_RIGHT_WRITE, &registry)
            .is_none());
        assert!(files
            .get(handle, genos_abi::USER_FILE_RIGHT_MANAGE, &registry)
            .is_none());
        assert!(files.close(handle, &mut registry));
        assert!(registry.is_empty());
    }

    #[test]
    fn cursor_updates_require_authority_and_saturate_without_altering_identity() {
        let mut files = FileHandles::new(1);
        let mut registry = HandleTable::<20>::new();
        let rights = USER_FILE_RIGHT_READ | USER_FILE_RIGHT_WRITE;
        let handle = files
            .allocate(PATH, INFO, rights, None, &mut registry)
            .unwrap();
        assert!(!files.advance(handle ^ 1, USER_FILE_RIGHT_WRITE, 3, &registry));
        assert!(!files.advance(handle, 1 << 63, 3, &registry));
        assert_eq!(files.get(handle, 0, &registry).unwrap().offset, 0);
        assert!(files.advance(handle, USER_FILE_RIGHT_WRITE, u64::MAX, &registry));
        assert!(files.advance(handle, USER_FILE_RIGHT_WRITE, 1, &registry));
        assert_eq!(files.get(handle, 0, &registry).unwrap().offset, u64::MAX);
        assert!(files.truncate(handle, &registry));
        let entry = files.get(handle, 0, &registry).unwrap();
        assert_eq!(
            (
                entry.handle,
                entry.path,
                entry.rights,
                entry.offset,
                entry.size
            ),
            (handle, PATH, rights, 0, 0)
        );
        let readonly = open(&mut files, &mut registry);
        assert!(!files.truncate(readonly, &registry));
        assert!(files.registry_is_consistent(&registry));
    }
}
