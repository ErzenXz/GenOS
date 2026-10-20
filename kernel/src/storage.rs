use kernel::scoped_cell::ScopedCell;

use kernel::vfs::{NodeKind, RamVfs};

use crate::{arch, serial};

const PCI_CONFIG_ADDRESS: u16 = 0x0cf8;
const PCI_CONFIG_DATA: u16 = 0x0cfc;
const ATA_COMMAND_READ: u8 = 0x20;
const ATA_COMMAND_WRITE: u8 = 0x30;
const ATA_COMMAND_FLUSH: u8 = 0xe7;
const ATA_STATUS_ERROR: u8 = 1;
const ATA_STATUS_DRQ: u8 = 1 << 3;
const ATA_STATUS_DF: u8 = 1 << 5;
const ATA_STATUS_BUSY: u8 = 1 << 7;
const ATA_STATUS_READY: u8 = 1 << 6;
const ATA_POLL_LIMIT: usize = 1_000_000;

const SECTOR_BYTES: usize = 512;
const CACHE_ENTRIES: usize = 8;
const PARTITION_TYPE_GENOS: u8 = 0x7f;
const PARTITION_TYPE_GENOS_READ_ONLY: u8 = 0x7e;
const PARTITION_ENTRY_OFFSET: usize = 446;
const PARTITION_ENTRY_BYTES: usize = 16;

const RECORD_MAGIC: [u8; 4] = *b"GFS2";
const RECORD_VERSION: u16 = 3;
const RECORD_COMMITTED: u8 = 0xa5;
const RECORD_HEADER_BYTES: usize = 64;
const RECORD_CHECKSUM_OFFSET: usize = 20;
const ENTRY_HEADER_BYTES: usize = 4;
const SLOT_SECTORS: u32 = 40;
const SLOT_BYTES: usize = SLOT_SECTORS as usize * SECTOR_BYTES;
pub const RECOVERY_SNAPSHOT_BYTES: usize = SLOT_BYTES;
const SLOT_OFFSETS: [u32; 2] = [1, 1 + SLOT_SECTORS];

// GFS2 keeps a whole bounded snapshot. Capacity growth must not silently
// outgrow its slot or length fields; a larger provider needs its own budgets.
const _: () = {
    assert!(kernel::vfs::MAX_NODES <= u8::MAX as usize);
    assert!(kernel::vfs::MAX_PATH_BYTES == genos_abi::USER_PATH_MAX);
    assert!(kernel::vfs::MAX_PATH_BYTES <= u8::MAX as usize);
    assert!(kernel::vfs::MAX_FILE_BYTES <= u16::MAX as usize);
    assert!(
        RECORD_HEADER_BYTES
            + kernel::vfs::MAX_NODES
                * (ENTRY_HEADER_BYTES + kernel::vfs::MAX_PATH_BYTES + kernel::vfs::MAX_FILE_BYTES)
            <= SLOT_BYTES
    );
};

pub const PERSISTENT_PATH: &str = "/USER/PERSIST.TXT";
pub const KEEP_PATH: &str = "/USER/KEEP.TXT";
pub const STATUS_PATH: &str = "/STORAGE.STATUS";
pub const TEMP_PATH: &str = "/TMP/SESSION.TXT";
pub const PERSISTENT_PAYLOAD: &[u8] = b"GenOS persistent storage survived a reboot.";
pub const KEEP_PAYLOAD: &[u8] = b"unrelated file remains intact";
pub const TEMP_PAYLOAD: &[u8] = b"session-only RAM data";

struct StorageState {
    buffer: [u8; SLOT_BYTES],
    recovery_candidate: RamVfs,
    io: AtaIo,
    mount_started: bool,
}

static STORAGE: ScopedCell<StorageState> = ScopedCell::new(StorageState {
    buffer: [0; SLOT_BYTES],
    recovery_candidate: RamVfs::new(),
    io: AtaIo {
        io_base: 0,
        control_base: 0,
    },
    mount_started: false,
});

fn reject_storage(message: &str) -> ! {
    arch::disable_interrupts();
    serial::println(message);
    arch::halt_loop();
}

// Synchronous BSP coordinator access; ordinary IRQ handlers never access this
// state. IRQs remain available during bounded PIO and callbacks cannot reenter.
fn with_storage<R>(operation: impl for<'a> FnOnce(&'a mut StorageState) -> R) -> R {
    crate::arch::with_execution_scope(kernel::execution_state::Scope::Storage, || {
        STORAGE
            .try_with(operation)
            .unwrap_or_else(|_| reject_storage("STORAGE_ACCESS_REJECTED policy=halt"))
    })
}

#[derive(Clone, Copy)]
struct PciIdeController {
    vendor: u16,
    device: u16,
    programming_interface: u8,
    io_base: u16,
    control_base: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PersistentBootState {
    Created,
    Restored,
    Recovered,
    ReadOnly,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StorageError {
    Device,
    InvalidPartition,
    InvalidRecord,
    NoSpace,
    Vfs,
}

/// A failed publication can have reached stable media even when its completion
/// was lost. Neither failure acknowledges the requested mutation to userspace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitFailure {
    NotPublished,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitOutcome {
    Committed,
    Rejected,
    Failed(CommitFailure),
}

/// Final power drain never replays an unacknowledged transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PowerDrainOutcome {
    Drained,
    Unavailable,
    Quarantined,
    Failed,
}

/// A recovery mount never creates, repairs, flushes or acknowledges a snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadOnlyRemountOutcome {
    Mounted { generation: u64 },
    Unavailable,
    InvalidSnapshot,
    IoFailure,
    NamespaceFull,
}

/// Recovery writes require a one-shot grant from the serial-console owner.
/// All outcomes leave ordinary persistent mutation authority sealed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryOutcome {
    Restored { generation: u64 },
    Repaired { generation: u64 },
    Unavailable,
    ReadOnly,
    InvalidSnapshot,
    IoFailure,
    NamespaceFull,
    GenerationExhausted,
    Failed(CommitFailure),
}

/// The device seam preserves the same cache and commit ordering in host fault
/// tests and the ATA implementation. Successful flush means preceding writes
/// are durable; an error makes no promise about the failing operation's effect.
trait BlockIo {
    fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), StorageError>;
    fn write(&mut self, lba: u32, data: &[u8; SECTOR_BYTES]) -> Result<(), StorageError>;
    fn flush(&mut self) -> Result<(), StorageError>;
}

struct AtaIo {
    io_base: u16,
    control_base: u16,
}

impl BlockIo for AtaIo {
    fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), StorageError> {
        ata_read_sector(self, lba, output)
    }

    fn write(&mut self, lba: u32, data: &[u8; SECTOR_BYTES]) -> Result<(), StorageError> {
        ata_write_sector(self, lba, data)
    }

    fn flush(&mut self) -> Result<(), StorageError> {
        ata_flush(self)
    }
}

#[derive(Clone, Copy)]
struct Partition {
    start_lba: u32,
    sectors: u32,
    read_only: bool,
}

#[derive(Clone, Copy)]
struct SlotSummary {
    generation: Option<u64>,
    blank: bool,
    readable: bool,
}

#[derive(Clone, Copy)]
struct CacheEntry {
    lba: u32,
    data: [u8; SECTOR_BYTES],
    age: u64,
    valid: bool,
    dirty: bool,
}

impl CacheEntry {
    const fn empty() -> Self {
        Self {
            lba: 0,
            data: [0; SECTOR_BYTES],
            age: 0,
            valid: false,
            dirty: false,
        }
    }
}

struct BlockCache {
    entries: [CacheEntry; CACHE_ENTRIES],
    clock: u64,
    hits: u64,
    misses: u64,
    writebacks: u64,
}

impl BlockCache {
    const fn new() -> Self {
        Self {
            entries: [CacheEntry::empty(); CACHE_ENTRIES],
            clock: 0,
            hits: 0,
            misses: 0,
            writebacks: 0,
        }
    }

    fn read(
        &mut self,
        lba: u32,
        output: &mut [u8; SECTOR_BYTES],
        io: &mut impl BlockIo,
    ) -> Result<(), StorageError> {
        self.clock = self.clock.saturating_add(1);
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.valid && entry.lba == lba)
        {
            self.hits = self.hits.saturating_add(1);
            self.entries[index].age = self.clock;
            output.copy_from_slice(&self.entries[index].data);
            return Ok(());
        }
        self.misses = self.misses.saturating_add(1);
        let index = self.replacement_index();
        self.writeback(index, io)?;
        // A failing device read may modify its output. Publish bytes and LBA
        // together only after success, preserving the previous cached sector.
        let mut loaded = [0; SECTOR_BYTES];
        io.read(lba, &mut loaded)?;
        self.entries[index].data = loaded;
        self.entries[index].lba = lba;
        self.entries[index].age = self.clock;
        self.entries[index].valid = true;
        self.entries[index].dirty = false;
        output.copy_from_slice(&self.entries[index].data);
        Ok(())
    }

    fn write(
        &mut self,
        lba: u32,
        data: &[u8; SECTOR_BYTES],
        io: &mut impl BlockIo,
    ) -> Result<(), StorageError> {
        self.clock = self.clock.saturating_add(1);
        let index = if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.valid && entry.lba == lba)
        {
            self.hits = self.hits.saturating_add(1);
            index
        } else {
            self.misses = self.misses.saturating_add(1);
            let index = self.replacement_index();
            self.writeback(index, io)?;
            index
        };
        self.entries[index].lba = lba;
        self.entries[index].data.copy_from_slice(data);
        self.entries[index].age = self.clock;
        self.entries[index].valid = true;
        self.entries[index].dirty = true;
        Ok(())
    }

    fn flush(&mut self, io: &mut impl BlockIo) -> Result<(), StorageError> {
        for index in 0..self.entries.len() {
            self.writeback(index, io)?;
        }
        io.flush()
    }

    fn discard(&mut self) {
        // Quarantine must never write back an unacknowledged transaction.
        self.entries.fill(CacheEntry::empty());
    }

    fn replacement_index(&self) -> usize {
        self.entries
            .iter()
            .position(|entry| !entry.valid)
            .unwrap_or_else(|| {
                self.entries
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, entry)| entry.age)
                    .map(|(index, _)| index)
                    .unwrap_or(0)
            })
    }

    fn writeback(&mut self, index: usize, io: &mut impl BlockIo) -> Result<(), StorageError> {
        if self.entries[index].valid && self.entries[index].dirty {
            io.write(self.entries[index].lba, &self.entries[index].data)?;
            self.entries[index].dirty = false;
            self.writebacks = self.writebacks.saturating_add(1);
        }
        Ok(())
    }
}

pub struct PersistentFs {
    partition: Option<Partition>,
    cache: BlockCache,
    active_slot: Option<usize>,
    generation: u64,
    read_only: bool,
    quarantine: Option<CommitFailure>,
}

impl PersistentFs {
    /// Stop mutation admission before the final bounded device flush. The
    /// coordinator has already stopped all processes and pending requests.
    pub fn drain_for_power(&mut self, vfs: &mut RamVfs) -> PowerDrainOutcome {
        with_storage(|state| {
            if state.io.io_base == 0 {
                self.read_only = true;
                self.cache.discard();
                return if self.quarantine.is_some() {
                    PowerDrainOutcome::Quarantined
                } else {
                    PowerDrainOutcome::Unavailable
                };
            }
            self.drain_for_power_with(vfs, &mut state.io)
        })
    }

    fn drain_for_power_with(
        &mut self,
        vfs: &mut RamVfs,
        io: &mut impl BlockIo,
    ) -> PowerDrainOutcome {
        self.read_only = true;
        // Commits finish synchronously. Dirty cache entries can only belong to
        // an abandoned transaction, and must never be written by shutdown.
        let dirty = self
            .cache
            .entries
            .iter()
            .any(|entry| entry.valid && entry.dirty);
        self.cache.discard();
        if self.quarantine.is_some() {
            self.publish_failure_status(vfs);
            return PowerDrainOutcome::Quarantined;
        }
        if self.partition.is_none() {
            return PowerDrainOutcome::Unavailable;
        }
        if dirty || io.flush().is_err() {
            self.quarantine = Some(CommitFailure::Unknown);
            self.publish_failure_status(vfs);
            return PowerDrainOutcome::Failed;
        }
        PowerDrainOutcome::Drained
    }

    /// Capture all persistent paths, kinds and exact bytes in the existing
    /// checksummed GFS2 representation. This does not acknowledge host storage.
    pub fn recovery_backup(
        &self,
        vfs: &RamVfs,
        output: &mut [u8; RECOVERY_SNAPSHOT_BYTES],
    ) -> bool {
        if encode_snapshot(vfs, self.generation.max(1), output).is_err() {
            output.fill(0);
            return false;
        }
        output[7] = RECORD_COMMITTED;
        let sum = checksum(output);
        output[RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4]
            .copy_from_slice(&sum.to_le_bytes());
        if validate_snapshot(output).is_err() {
            output.fill(0);
            return false;
        }
        true
    }

    /// The caller consumes its grant before entry; no writable authority escapes
    /// this synchronous operation, including after a failed device completion.
    pub fn recovery_restore(
        &mut self,
        vfs: &mut RamVfs,
        snapshot: &[u8; RECOVERY_SNAPSHOT_BYTES],
    ) -> RecoveryOutcome {
        with_storage(|state| {
            if state.io.io_base == 0 {
                self.read_only = true;
                self.cache.discard();
                state.buffer.fill(0);
                state.recovery_candidate = RamVfs::new();
                return RecoveryOutcome::Unavailable;
            }
            self.recovery_write_with(
                vfs,
                Some(snapshot),
                &mut state.io,
                &mut state.buffer,
                &mut state.recovery_candidate,
            )
        })
    }

    pub fn recovery_repair(&mut self, vfs: &mut RamVfs) -> RecoveryOutcome {
        with_storage(|state| {
            if state.io.io_base == 0 {
                self.read_only = true;
                self.cache.discard();
                state.buffer.fill(0);
                state.recovery_candidate = RamVfs::new();
                return RecoveryOutcome::Unavailable;
            }
            self.recovery_write_with(
                vfs,
                None,
                &mut state.io,
                &mut state.buffer,
                &mut state.recovery_candidate,
            )
        })
    }

    fn recovery_write_with(
        &mut self,
        vfs: &mut RamVfs,
        snapshot: Option<&[u8; RECOVERY_SNAPSHOT_BYTES]>,
        io: &mut impl BlockIo,
        buffer: &mut [u8; SLOT_BYTES],
        candidate: &mut RamVfs,
    ) -> RecoveryOutcome {
        self.read_only = true;
        self.cache.discard();
        *candidate = RamVfs::new();
        let result = self.recovery_write_candidate(vfs, snapshot, io, buffer, candidate);
        self.read_only = true;
        self.cache.discard();
        *candidate = RamVfs::new();
        buffer.fill(0);
        result
    }

    fn recovery_write_candidate(
        &mut self,
        vfs: &mut RamVfs,
        snapshot: Option<&[u8; RECOVERY_SNAPSHOT_BYTES]>,
        io: &mut impl BlockIo,
        buffer: &mut [u8; SLOT_BYTES],
        candidate: &mut RamVfs,
    ) -> RecoveryOutcome {
        use RecoveryOutcome as Outcome;
        if snapshot.is_some_and(|bytes| validate_snapshot(bytes).is_err()) {
            return Outcome::InvalidSnapshot;
        }
        // A previous inspection remount seals the in-memory partition. Read
        // the actual partition policy again; a type-0x7e volume is never writable.
        let partition = match discover_partition(&mut self.cache, io) {
            Ok(partition) => partition,
            Err(StorageError::Device) => return Outcome::IoFailure,
            Err(_) => return Outcome::Unavailable,
        };
        if partition.read_only {
            return Outcome::ReadOnly;
        }
        let generation = match self.read_only_candidate(vfs, io, buffer, candidate) {
            ReadOnlyRemountOutcome::Mounted { generation } => generation,
            ReadOnlyRemountOutcome::Unavailable => return Outcome::Unavailable,
            ReadOnlyRemountOutcome::InvalidSnapshot => return Outcome::InvalidSnapshot,
            ReadOnlyRemountOutcome::IoFailure => return Outcome::IoFailure,
            ReadOnlyRemountOutcome::NamespaceFull => return Outcome::NamespaceFull,
        };
        if generation == u64::MAX {
            return Outcome::GenerationExhausted;
        }
        if let Some(snapshot) = snapshot {
            // Remove the selected media's persistent paths from the private
            // namespace, retaining session/initrd data and its reserved status.
            *candidate = RamVfs::new();
            if vfs.find("/").is_some() {
                candidate.init_root();
            }
            for node in vfs.list_root() {
                if kernel::path_policy::is_user_writable_path(node.path()) {
                    continue;
                }
                let inserted = match node.kind() {
                    NodeKind::File => candidate.write(node.path(), node.data()),
                    NodeKind::Directory => candidate.mkdir(node.path()),
                };
                if inserted.is_err() {
                    return Outcome::NamespaceFull;
                }
            }
            if apply_snapshot_entries(candidate, snapshot).is_err() {
                return Outcome::NamespaceFull;
            }
        }
        if !seed_status(candidate, b"state=readonly\nview=recovered-media") {
            return Outcome::NamespaceFull;
        }
        self.partition = Some(partition);
        self.generation = generation;
        self.quarantine = None;
        // The storage owner grants only this already validated candidate one
        // publication through the same cache/barriers as ordinary commits.
        self.read_only = false;
        let outcome = self.commit_with(candidate, io, buffer);
        self.read_only = true;
        match outcome {
            CommitOutcome::Committed => {
                vfs.copy_from(candidate);
                if snapshot.is_some() {
                    Outcome::Restored {
                        generation: self.generation,
                    }
                } else {
                    Outcome::Repaired {
                        generation: self.generation,
                    }
                }
            }
            CommitOutcome::Failed(failure) => {
                // The prior recovery view can contain an unacknowledged media
                // snapshot. Only ordinary sync rollback is last-acknowledged.
                seed_status(vfs, match failure {
                    CommitFailure::NotPublished => b"state=readonly\ncommit=not-published\nview=retained-ram\nrecovery=remount",
                    CommitFailure::Unknown => b"state=readonly\ncommit=unknown\nview=retained-ram\nrecovery=remount",
                });
                Outcome::Failed(failure)
            }
            CommitOutcome::Rejected => Outcome::InvalidSnapshot,
        }
    }

    /// Irreversibly revoke writable access, then replace only persistent RAM
    /// files after a complete media read. Failures preserve the prior RAM view.
    /// The coordinator must have stopped userspace before calling this method.
    pub fn remount_read_only(&mut self, vfs: &mut RamVfs) -> ReadOnlyRemountOutcome {
        with_storage(|state| {
            if state.io.io_base == 0 {
                self.read_only = true;
                self.cache.discard();
                return ReadOnlyRemountOutcome::Unavailable;
            }
            self.remount_read_only_with(
                vfs,
                &mut state.io,
                &mut state.buffer,
                &mut state.recovery_candidate,
            )
        })
    }

    fn remount_read_only_with(
        &mut self,
        vfs: &mut RamVfs,
        io: &mut impl BlockIo,
        buffer: &mut [u8; SLOT_BYTES],
        candidate: &mut RamVfs,
    ) -> ReadOnlyRemountOutcome {
        self.read_only = true;
        // Discard before any read: cache eviction must never replay a dirty
        // entry from the abandoned writable session, including on failure.
        self.cache.discard();
        let result = self.read_only_candidate(vfs, io, buffer, candidate);
        if let ReadOnlyRemountOutcome::Mounted { generation } = result {
            vfs.copy_from(candidate);
            self.generation = generation;
            self.quarantine = None;
        }
        // The scratch namespace must not retain partial or previous exports.
        *candidate = RamVfs::new();
        self.cache.discard();
        result
    }

    fn read_only_candidate(
        &mut self,
        vfs: &RamVfs,
        io: &mut impl BlockIo,
        buffer: &mut [u8; SLOT_BYTES],
        candidate: &mut RamVfs,
    ) -> ReadOnlyRemountOutcome {
        use ReadOnlyRemountOutcome as Outcome;
        let mut partition = match discover_partition(&mut self.cache, io) {
            Ok(partition) => partition,
            Err(StorageError::Device) => return Outcome::IoFailure,
            Err(_) => return Outcome::Unavailable,
        };
        partition.read_only = true;
        self.partition = Some(partition);
        let mut slots = [SlotSummary {
            generation: None,
            blank: false,
            readable: true,
        }; 2];
        for (slot, summary) in slots.iter_mut().enumerate() {
            if self.read_slot_with(slot, buffer, io).is_err() {
                return Outcome::IoFailure;
            }
            summary.generation = validate_snapshot(buffer).ok();
        }
        let Some(selected) = newest_valid_slot(&slots) else {
            return Outcome::InvalidSnapshot;
        };
        // Reread from the device rather than accepting cache bytes from an
        // earlier scan; partial reads cannot expose a partial namespace.
        self.cache.discard();
        if self.read_slot_with(selected, buffer, io).is_err() {
            return Outcome::IoFailure;
        }
        let generation = match validate_snapshot(buffer) {
            Ok(generation) if Some(generation) == slots[selected].generation => generation,
            _ => return Outcome::InvalidSnapshot,
        };
        *candidate = RamVfs::new();
        if vfs.find("/").is_some() {
            candidate.init_root();
        }
        for node in vfs.list_root() {
            if kernel::path_policy::is_user_writable_path(node.path()) {
                continue;
            }
            let inserted = match node.kind() {
                NodeKind::File => candidate.write(node.path(), node.data()),
                NodeKind::Directory => candidate.mkdir(node.path()),
            };
            if inserted.is_err() {
                return Outcome::NamespaceFull;
            }
        }
        if apply_snapshot_entries(candidate, buffer).is_err()
            || !seed_status(candidate, b"state=readonly\nview=recovered-media")
        {
            return Outcome::NamespaceFull;
        }
        self.active_slot = Some(selected);
        Outcome::Mounted { generation }
    }

    fn unavailable() -> Self {
        Self {
            partition: None,
            cache: BlockCache::new(),
            active_slot: None,
            generation: 0,
            read_only: true,
            quarantine: None,
        }
    }

    pub fn sync(&mut self, vfs: &mut RamVfs, restore: impl FnOnce(&mut RamVfs)) -> CommitOutcome {
        with_storage(|state| self.sync_with(vfs, restore, &mut state.io, &mut state.buffer))
    }

    fn sync_with(
        &mut self,
        vfs: &mut RamVfs,
        restore: impl FnOnce(&mut RamVfs),
        io: &mut impl BlockIo,
        buffer: &mut [u8; SLOT_BYTES],
    ) -> CommitOutcome {
        let outcome = self.commit_with(vfs, io, buffer);
        if outcome != CommitOutcome::Committed {
            restore(vfs);
            // Restore first so the prior healthy status cannot overwrite the
            // quarantine diagnostic along with the last acknowledged files.
            self.publish_failure_status(vfs);
        }
        outcome
    }

    pub fn read_only(&self) -> bool {
        self.read_only || self.quarantine.is_some()
    }

    fn publish_failure_status(&self, vfs: &mut RamVfs) {
        if let Some(failure) = self.quarantine {
            seed_status(vfs, match failure {
                CommitFailure::NotPublished => b"state=readonly\ncommit=not-published\nview=last-acknowledged\nrecovery=remount",
                CommitFailure::Unknown => b"state=readonly\ncommit=unknown\nview=last-acknowledged\nrecovery=remount",
            });
        }
    }

    fn commit_with(
        &mut self,
        vfs: &RamVfs,
        io: &mut impl BlockIo,
        buffer: &mut [u8; SLOT_BYTES],
    ) -> CommitOutcome {
        let Some(partition) = self.partition else {
            return CommitOutcome::Rejected;
        };
        if self.read_only() {
            return CommitOutcome::Rejected;
        }
        let target = self.active_slot.map(|slot| slot ^ 1).unwrap_or(0);
        let Some(generation) = self.generation.checked_add(1) else {
            return CommitOutcome::Rejected;
        };
        if encode_snapshot(vfs, generation, buffer).is_err() {
            return CommitOutcome::Rejected;
        }
        let Some(base) = partition.start_lba.checked_add(SLOT_OFFSETS[target]) else {
            return CommitOutcome::Rejected;
        };
        let mut publishing = false;
        let result = (|| -> Result<(), StorageError> {
            let mut sector = [0u8; SECTOR_BYTES];

            // Invalidate the destination before any payload sector can replace the
            // previous generation. A crash anywhere before the final header write
            // leaves this slot uncommitted and the other slot authoritative.
            sector.copy_from_slice(&buffer[..SECTOR_BYTES]);
            self.cache.write(base, &sector, io)?;
            self.cache.flush(io)?;
            for index in 1..SLOT_SECTORS as usize {
                sector.copy_from_slice(&buffer[index * SECTOR_BYTES..(index + 1) * SECTOR_BYTES]);
                self.cache.write(base + index as u32, &sector, io)?;
            }
            self.cache.flush(io)?;

            buffer[7] = RECORD_COMMITTED;
            buffer[RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4].fill(0);
            let checksum = checksum(buffer);
            buffer[RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4]
                .copy_from_slice(&checksum.to_le_bytes());
            sector.copy_from_slice(&buffer[..SECTOR_BYTES]);
            // From here even a reported write/flush failure may have published
            // the new generation. A RAM rollback cannot settle media state.
            publishing = true;
            self.cache.write(base, &sector, io)?;
            self.cache.flush(io)?;
            Ok(())
        })();
        if result.is_err() {
            let failure = if publishing {
                CommitFailure::Unknown
            } else {
                CommitFailure::NotPublished
            };
            self.quarantine = Some(failure);
            self.cache.discard();
            serial::println(match failure {
                CommitFailure::Unknown => "PERSISTENT_STORAGE_QUARANTINED outcome=unknown",
                CommitFailure::NotPublished => {
                    "PERSISTENT_STORAGE_QUARANTINED outcome=not-published"
                }
            });
            return CommitOutcome::Failed(failure);
        }

        self.active_slot = Some(target);
        self.generation = generation;
        serial::trace::print("PERSISTENT_COMMIT_OK generation=");
        serial::trace::print_u64(generation);
        serial::trace::print(" slot=");
        serial::trace::print_u64(target as u64);
        serial::trace::println("");
        CommitOutcome::Committed
    }

    fn read_slot_with(
        &mut self,
        slot: usize,
        output: &mut [u8; SLOT_BYTES],
        io: &mut impl BlockIo,
    ) -> Result<(), StorageError> {
        let partition = self.partition.ok_or(StorageError::InvalidPartition)?;
        let base = partition
            .start_lba
            .checked_add(SLOT_OFFSETS[slot])
            .ok_or(StorageError::InvalidPartition)?;
        let mut sector = [0u8; SECTOR_BYTES];
        for index in 0..SLOT_SECTORS as usize {
            self.cache.read(base + index as u32, &mut sector, io)?;
            output[index * SECTOR_BYTES..(index + 1) * SECTOR_BYTES].copy_from_slice(&sector);
        }
        Ok(())
    }
}

pub fn init_session_ramfs(vfs: &mut RamVfs) -> bool {
    let clean = vfs.find("/TMP").is_none() && vfs.find(TEMP_PATH).is_none();
    if !clean || vfs.mkdir("/TMP").is_err() || vfs.write(TEMP_PATH, TEMP_PAYLOAD).is_err() {
        return false;
    }
    serial::println("RAMFS_TEMP_CLEAN_OK");
    serial::println("RAMFS_TEMP_READY path=/TMP/SESSION.TXT");
    true
}

pub fn mount_or_create(vfs: &mut RamVfs) -> (PersistentBootState, PersistentFs) {
    with_storage(|state| {
        if state.mount_started {
            reject_storage("STORAGE_MOUNT_REJECTED policy=halt");
        }
        state.mount_started = true;
        let controller = match discover_pci_ide_controller() {
            Ok(controller) => controller,
            Err(_) => {
                serial::println("PCI_STORAGE_CONTROLLER_UNAVAILABLE");
                return unavailable(vfs);
            }
        };
        state.io = AtaIo {
            io_base: controller.io_base,
            control_base: controller.control_base,
        };
        serial::print("PCI_STORAGE_CONTROLLER_READY vendor=0x");
        serial::print_hex(controller.vendor as u64);
        serial::print(" device=0x");
        serial::print_hex(controller.device as u64);
        serial::print(" prog_if=0x");
        serial::print_hex(controller.programming_interface as u64);
        serial::print(" io=0x");
        serial::print_hex(controller.io_base as u64);
        serial::print(" control=0x");
        serial::print_hex(controller.control_base as u64);
        serial::println("");
        serial::println("BLOCK_DEVICE_READY driver=ata-pio sector_bytes=512");
        mount_device_with(vfs, &mut state.io, &mut state.buffer)
    })
}

fn mount_device_with(
    vfs: &mut RamVfs,
    io: &mut impl BlockIo,
    buffer: &mut [u8; SLOT_BYTES],
) -> (PersistentBootState, PersistentFs) {
    // Reserve the diagnostic node before importing a possibly full volume.
    // Later quarantine status updates must not require another VFS slot.
    if !seed_status(vfs, b"state=error") {
        return unavailable(vfs);
    }
    let mut cache = BlockCache::new();
    let partition = match discover_partition(&mut cache, io) {
        Ok(partition) => partition,
        Err(_) => return unavailable(vfs),
    };
    serial::print("PARTITION_DISCOVERED scheme=mbr type=");
    if partition.read_only {
        serial::print("0x7e");
    } else {
        serial::print("0x7f");
    }
    serial::print(" start=");
    serial::print_u64(partition.start_lba as u64);
    serial::print(" sectors=");
    serial::print_u64(partition.sectors as u64);
    serial::println("");
    serial::println("BLOCK_CACHE_READY entries=8 policy=write-back");

    let mut fs = PersistentFs {
        partition: Some(partition),
        cache,
        active_slot: None,
        generation: 0,
        read_only: partition.read_only,
        quarantine: None,
    };
    let mut summaries = [SlotSummary {
        generation: None,
        blank: true,
        readable: false,
    }; 2];
    for (slot, summary) in summaries.iter_mut().enumerate() {
        let readable = fs.read_slot_with(slot, buffer, io).is_ok();
        *summary = SlotSummary {
            generation: readable.then(|| validate_snapshot(buffer).ok()).flatten(),
            blank: readable && buffer.iter().all(|byte| *byte == 0),
            readable,
        };
    }

    if let Some(selected) = newest_valid_slot(&summaries) {
        if fs.read_slot_with(selected, buffer, io).is_err() || apply_snapshot(vfs, buffer).is_err()
        {
            return unavailable(vfs);
        }
        fs.active_slot = Some(selected);
        fs.generation = summaries[selected].generation.unwrap_or(0);
        if fs.read_only {
            seed_status(vfs, b"state=readonly");
            serial::print("PERSISTENT_STORAGE_RESTORED generation=");
            serial::print_u64(fs.generation);
            serial::println("");
            serial::println("PERSISTENT_STORAGE_READ_ONLY");
            serial::println("PERSISTENT_STORAGE_READY");
            report_cache(&fs.cache);
            return (PersistentBootState::ReadOnly, fs);
        }
        let other = selected ^ 1;
        let recovered = !summaries[other].readable
            || (!summaries[other].blank && summaries[other].generation.is_none());
        if recovered {
            seed_status(vfs, b"state=recovered");
            serial::println("PERSISTENT_STORAGE_RECOVERED_TORN_WRITE");
            serial::println("CRASH_SAFE_STORAGE_READY");
            serial::println("PERSISTENT_STORAGE_READY");
            report_cache(&fs.cache);
            return (PersistentBootState::Recovered, fs);
        }
        seed_status(vfs, b"state=healthy");
        serial::print("PERSISTENT_STORAGE_RESTORED generation=");
        serial::print_u64(fs.generation);
        serial::println("");
        serial::println("PERSISTENT_STORAGE_READY");
        report_cache(&fs.cache);
        return (PersistentBootState::Restored, fs);
    }

    if !fs.read_only && summaries.iter().all(|slot| slot.readable && slot.blank) {
        // Creation must not leave unacknowledged seed files visible in RAM.
        // Boot provides an empty /USER namespace; refuse conflicting seeds.
        let clean = vfs.find(PERSISTENT_PATH).is_none() && vfs.find(KEEP_PATH).is_none();
        if clean {
            let created = vfs.write(PERSISTENT_PATH, PERSISTENT_PAYLOAD).is_ok()
                && vfs.write(KEEP_PATH, KEEP_PAYLOAD).is_ok();
            if created && fs.commit_with(vfs, io, buffer) == CommitOutcome::Committed {
                seed_status(vfs, b"state=healthy");
                serial::println("PERSISTENT_STORAGE_CREATED files=2 generation=1");
                serial::println("PERSISTENT_STORAGE_READY");
                report_cache(&fs.cache);
                return (PersistentBootState::Created, fs);
            }
            let _ = vfs.remove(PERSISTENT_PATH);
            let _ = vfs.remove(KEEP_PATH);
            if fs.quarantine.is_some() {
                fs.publish_failure_status(vfs);
                serial::println("PERSISTENT_STORAGE_UNAVAILABLE");
                return (PersistentBootState::Unavailable, fs);
            }
        }
    }

    unavailable(vfs)
}

fn unavailable(vfs: &mut RamVfs) -> (PersistentBootState, PersistentFs) {
    seed_status(vfs, b"state=error");
    serial::println("PERSISTENT_STORAGE_UNAVAILABLE");
    (
        PersistentBootState::Unavailable,
        PersistentFs::unavailable(),
    )
}

fn report_cache(cache: &BlockCache) {
    serial::print("BLOCK_CACHE_STATS hits=");
    serial::print_u64(cache.hits);
    serial::print(" misses=");
    serial::print_u64(cache.misses);
    serial::print(" writebacks=");
    serial::print_u64(cache.writebacks);
    serial::println("");
    if cache.hits > 0 {
        serial::println("BLOCK_CACHE_HIT_OK");
    }
}

fn seed_status(vfs: &mut RamVfs, status: &[u8]) -> bool {
    if vfs.write(STATUS_PATH, status).is_err() {
        serial::println("STORAGE_STATUS_VFS_FAILED");
        false
    } else {
        true
    }
}

fn discover_pci_ide_controller() -> Result<PciIdeController, StorageError> {
    for bus in 0u16..=255 {
        for device in 0u8..32 {
            for function in 0u8..8 {
                let id = pci_read(bus as u8, device, function, 0x00);
                let vendor = id as u16;
                if vendor == u16::MAX {
                    continue;
                }
                let class = pci_read(bus as u8, device, function, 0x08);
                if (class >> 24) as u8 != 0x01 || (class >> 16) as u8 != 0x01 {
                    continue;
                }
                let programming_interface = (class >> 8) as u8;
                let (io_base, control_base) = if programming_interface & 0x01 == 0 {
                    (0x1f0, 0x3f6)
                } else {
                    let command = pci_read(bus as u8, device, function, 0x04);
                    let bar0 = pci_read(bus as u8, device, function, 0x10);
                    let bar1 = pci_read(bus as u8, device, function, 0x14);
                    let io = (bar0 & 0xfffc) as u16;
                    let control = (bar1 & 0xfffc) as u16;
                    if io == 0 || control == 0 {
                        return Err(StorageError::Device);
                    }
                    pci_write(bus as u8, device, function, 0x04, command | 1);
                    (io, control)
                };
                let command = pci_read(bus as u8, device, function, 0x04);
                pci_write(bus as u8, device, function, 0x04, command | 1);
                return Ok(PciIdeController {
                    vendor,
                    device: (id >> 16) as u16,
                    programming_interface,
                    io_base,
                    control_base,
                });
            }
        }
    }
    Err(StorageError::Device)
}

fn pci_read(bus: u8, device: u8, function: u8, offset: u8) -> u32 {
    let address = 0x8000_0000u32
        | (bus as u32) << 16
        | (device as u32) << 11
        | (function as u32) << 8
        | u32::from(offset & 0xfc);
    unsafe {
        arch::outl(PCI_CONFIG_ADDRESS, address);
        arch::inl(PCI_CONFIG_DATA)
    }
}

fn pci_write(bus: u8, device: u8, function: u8, offset: u8, value: u32) {
    let address = 0x8000_0000u32
        | (bus as u32) << 16
        | (device as u32) << 11
        | (function as u32) << 8
        | u32::from(offset & 0xfc);
    unsafe {
        arch::outl(PCI_CONFIG_ADDRESS, address);
        arch::outl(PCI_CONFIG_DATA, value);
    }
}

fn ata_port(io: &AtaIo, offset: u16) -> u16 {
    io.io_base + offset
}

fn discover_partition(
    cache: &mut BlockCache,
    io: &mut impl BlockIo,
) -> Result<Partition, StorageError> {
    let mut mbr = [0u8; SECTOR_BYTES];
    cache.read(0, &mut mbr, io)?;
    let mut cached_mbr = [0u8; SECTOR_BYTES];
    cache.read(0, &mut cached_mbr, io)?;
    if cached_mbr != mbr {
        return Err(StorageError::Device);
    }
    if mbr[510..512] != [0x55, 0xaa] {
        return Err(StorageError::InvalidPartition);
    }
    for index in 0..4 {
        let offset = PARTITION_ENTRY_OFFSET + index * PARTITION_ENTRY_BYTES;
        let partition_type = mbr[offset + 4];
        if !matches!(
            partition_type,
            PARTITION_TYPE_GENOS | PARTITION_TYPE_GENOS_READ_ONLY
        ) {
            continue;
        }
        let start_lba = u32::from_le_bytes(
            mbr[offset + 8..offset + 12]
                .try_into()
                .map_err(|_| StorageError::InvalidPartition)?,
        );
        let sectors = u32::from_le_bytes(
            mbr[offset + 12..offset + 16]
                .try_into()
                .map_err(|_| StorageError::InvalidPartition)?,
        );
        let required = 1 + SLOT_SECTORS * 2;
        if start_lba > 0 && sectors >= required && start_lba.checked_add(sectors).is_some() {
            return Ok(Partition {
                start_lba,
                sectors,
                read_only: partition_type == PARTITION_TYPE_GENOS_READ_ONLY,
            });
        }
    }
    Err(StorageError::InvalidPartition)
}

fn newest_valid_slot(slots: &[SlotSummary; 2]) -> Option<usize> {
    match (slots[0].generation, slots[1].generation) {
        (Some(left), Some(right)) => Some(usize::from(right > left)),
        (Some(_), None) => Some(0),
        (None, Some(_)) => Some(1),
        (None, None) => None,
    }
}

fn encode_snapshot(
    vfs: &RamVfs,
    generation: u64,
    output: &mut [u8; SLOT_BYTES],
) -> Result<(), StorageError> {
    output.fill(0);
    output[..4].copy_from_slice(&RECORD_MAGIC);
    output[4..6].copy_from_slice(&RECORD_VERSION.to_le_bytes());
    output[7] = 0;
    output[8..16].copy_from_slice(&generation.to_le_bytes());
    let mut cursor = RECORD_HEADER_BYTES;
    let mut entries = 0u8;
    for node in vfs.list_root() {
        if !kernel::path_policy::is_user_writable_path(node.path()) {
            continue;
        }
        let path = node.path().as_bytes();
        let data = match node.kind() {
            NodeKind::File => node.data(),
            NodeKind::Directory => &[],
        };
        let end = cursor
            .checked_add(ENTRY_HEADER_BYTES + path.len() + data.len())
            .filter(|end| *end <= SLOT_BYTES)
            .ok_or(StorageError::NoSpace)?;
        if entries == u8::MAX || path.is_empty() || path.len() > u8::MAX as usize {
            return Err(StorageError::NoSpace);
        }
        output[cursor] = path.len() as u8;
        output[cursor + 1] = match node.kind() {
            NodeKind::File => 1,
            NodeKind::Directory => 2,
        };
        output[cursor + 2..cursor + 4].copy_from_slice(&(data.len() as u16).to_le_bytes());
        cursor += ENTRY_HEADER_BYTES;
        output[cursor..cursor + path.len()].copy_from_slice(path);
        // Runtime path authority and VFS lookup are case-insensitive. Preserve
        // the filename spelling while canonicalizing the format's /USER/ root,
        // so an acknowledged /user/name write cannot disappear on remount.
        output[cursor..cursor + 6].copy_from_slice(b"/USER/");
        cursor += path.len();
        output[cursor..cursor + data.len()].copy_from_slice(data);
        cursor += data.len();
        debug_assert_eq!(cursor, end);
        entries = entries.saturating_add(1);
    }
    if entries == 0 {
        return Err(StorageError::InvalidRecord);
    }
    output[6] = entries;
    output[16..20].copy_from_slice(&(cursor as u32).to_le_bytes());
    Ok(())
}

fn validate_snapshot(snapshot: &[u8; SLOT_BYTES]) -> Result<u64, StorageError> {
    if snapshot[..4] != RECORD_MAGIC
        || u16::from_le_bytes([snapshot[4], snapshot[5]]) != RECORD_VERSION
        || snapshot[6] == 0
        || snapshot[6] as usize > kernel::vfs::MAX_NODES - 2
        || snapshot[7] != RECORD_COMMITTED
    {
        return Err(StorageError::InvalidRecord);
    }
    let used = u32::from_le_bytes(
        snapshot[16..20]
            .try_into()
            .map_err(|_| StorageError::InvalidRecord)?,
    ) as usize;
    if !(RECORD_HEADER_BYTES..=SLOT_BYTES).contains(&used) {
        return Err(StorageError::InvalidRecord);
    }
    let expected = u32::from_le_bytes(
        snapshot[RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4]
            .try_into()
            .map_err(|_| StorageError::InvalidRecord)?,
    );
    if checksum(snapshot) != expected {
        return Err(StorageError::InvalidRecord);
    }
    let mut cursor = RECORD_HEADER_BYTES;
    let mut prior: [Option<(&str, NodeKind)>; kernel::vfs::MAX_NODES] =
        [None; kernel::vfs::MAX_NODES];
    for index in 0..snapshot[6] as usize {
        let (path, kind, data, next) = decode_entry(snapshot, cursor, used)?;
        let path = core::str::from_utf8(path).map_err(|_| StorageError::InvalidRecord)?;
        if !path.starts_with("/USER/")
            || !kernel::path_policy::valid_absolute_path(path)
            || data.len() > kernel::vfs::MAX_FILE_BYTES
            || prior[..index]
                .iter()
                .flatten()
                .any(|(other, _)| other.eq_ignore_ascii_case(path))
        {
            return Err(StorageError::InvalidRecord);
        }
        let parent = &path[..path.rfind('/').ok_or(StorageError::InvalidRecord)?];
        if parent != "/USER"
            && !prior[..index].iter().flatten().any(|(other, kind)| {
                *kind == NodeKind::Directory && other.eq_ignore_ascii_case(parent)
            })
        {
            return Err(StorageError::InvalidRecord);
        }
        prior[index] = Some((path, kind));
        cursor = next;
    }
    if cursor != used {
        return Err(StorageError::InvalidRecord);
    }
    Ok(u64::from_le_bytes(
        snapshot[8..16]
            .try_into()
            .map_err(|_| StorageError::InvalidRecord)?,
    ))
}

#[inline(never)]
fn apply_snapshot(vfs: &mut RamVfs, snapshot: &[u8; SLOT_BYTES]) -> Result<(), StorageError> {
    validate_snapshot(snapshot)?;
    // Decode into a bounded private namespace. A later malformed entry or
    // exhausted VFS must not expose an earlier portion of an unmounted volume.
    // This boot-only scratch value is below 32 KiB on the owned 2 MiB stack.
    let mut candidate = RamVfs::new();
    if vfs.find("/").is_some() {
        candidate.init_root();
    }
    for node in vfs.list_root() {
        match node.kind() {
            NodeKind::File => candidate.write(node.path(), node.data()),
            NodeKind::Directory => candidate.mkdir(node.path()),
        }
        .map_err(|_| StorageError::Vfs)?;
    }
    apply_snapshot_entries(&mut candidate, snapshot)?;
    *vfs = candidate;
    Ok(())
}

fn apply_snapshot_entries(
    candidate: &mut RamVfs,
    snapshot: &[u8; SLOT_BYTES],
) -> Result<(), StorageError> {
    let used = u32::from_le_bytes(
        snapshot[16..20]
            .try_into()
            .map_err(|_| StorageError::InvalidRecord)?,
    ) as usize;
    let mut cursor = RECORD_HEADER_BYTES;
    for _ in 0..snapshot[6] {
        let (path, kind, data, next) = decode_entry(snapshot, cursor, used)?;
        let path = core::str::from_utf8(path).map_err(|_| StorageError::InvalidRecord)?;
        if !path.starts_with("/USER/") || candidate.find(path).is_some() {
            return Err(StorageError::InvalidRecord);
        }
        match kind {
            NodeKind::File => candidate.write(path, data).map_err(|_| StorageError::Vfs)?,
            NodeKind::Directory => candidate.mkdir(path).map_err(|_| StorageError::Vfs)?,
        }
        cursor = next;
    }
    Ok(())
}

type DecodedEntry<'a> = (&'a [u8], NodeKind, &'a [u8], usize);

fn decode_entry(
    snapshot: &[u8; SLOT_BYTES],
    cursor: usize,
    used: usize,
) -> Result<DecodedEntry<'_>, StorageError> {
    if cursor + ENTRY_HEADER_BYTES > used {
        return Err(StorageError::InvalidRecord);
    }
    let path_len = snapshot[cursor] as usize;
    let kind = match snapshot[cursor + 1] {
        1 => NodeKind::File,
        2 => NodeKind::Directory,
        _ => return Err(StorageError::InvalidRecord),
    };
    let data_len = u16::from_le_bytes([snapshot[cursor + 2], snapshot[cursor + 3]]) as usize;
    if path_len == 0 || (kind == NodeKind::Directory && data_len != 0) {
        return Err(StorageError::InvalidRecord);
    }
    let path_start = cursor + ENTRY_HEADER_BYTES;
    let data_start = path_start
        .checked_add(path_len)
        .ok_or(StorageError::InvalidRecord)?;
    let end = data_start
        .checked_add(data_len)
        .filter(|end| *end <= used)
        .ok_or(StorageError::InvalidRecord)?;
    Ok((
        &snapshot[path_start..data_start],
        kind,
        &snapshot[data_start..end],
        end,
    ))
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for (index, byte) in bytes.iter().enumerate() {
        if (RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4).contains(&index) {
            hash ^= 0;
        } else {
            hash ^= *byte as u32;
        }
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn ata_read_sector(
    io: &AtaIo,
    lba: u32,
    sector: &mut [u8; SECTOR_BYTES],
) -> Result<(), StorageError> {
    select_sector(io, lba, ATA_COMMAND_READ)?;
    for index in 0..256 {
        let word = unsafe { arch::inw(ata_port(io, 0)) }.to_le_bytes();
        sector[index * 2] = word[0];
        sector[index * 2 + 1] = word[1];
    }
    ata_settle(io);
    wait_not_busy(io)
}

fn ata_write_sector(io: &AtaIo, lba: u32, sector: &[u8; SECTOR_BYTES]) -> Result<(), StorageError> {
    select_sector(io, lba, ATA_COMMAND_WRITE)?;
    for chunk in sector.chunks_exact(2) {
        unsafe { arch::outw(ata_port(io, 0), u16::from_le_bytes([chunk[0], chunk[1]])) };
    }
    ata_settle(io);
    wait_not_busy(io)
}

fn ata_flush(io: &AtaIo) -> Result<(), StorageError> {
    ata_flush_with(&mut AtaControlPorts(io), ATA_POLL_LIMIT)
}

trait AtaControl {
    fn status(&mut self) -> u8;
    fn error(&mut self) -> u8;
    fn command(&mut self, command: u8);
    fn settle(&mut self);
}

struct AtaControlPorts<'a>(&'a AtaIo);

impl AtaControl for AtaControlPorts<'_> {
    fn status(&mut self) -> u8 {
        // SAFETY: the single-BSP storage owner reads the discovered IDE status
        // port; no other command or interrupt handler accesses this channel.
        unsafe { arch::inb(ata_port(self.0, 7)) }
    }
    fn error(&mut self) -> u8 {
        // SAFETY: the same exclusively owned controller supplies this error
        // register after status indicated a failed command; no RAM is aliased.
        unsafe { arch::inb(ata_port(self.0, 1)) }
    }
    fn command(&mut self, command: u8) {
        // SAFETY: the storage owner has observed an idle data phase on this
        // discovered controller. Only a bounded supported command is submitted.
        unsafe { arch::outb(ata_port(self.0, 7), command) };
    }
    fn settle(&mut self) {
        ata_settle(self.0);
    }
}

fn ata_settle(io: &AtaIo) {
    // SAFETY: the discovered control port is the channel's alternate status.
    // Four PIO register cycles (at least 120 ns each under the supported ATA
    // timing contract) exceed ATA's 400 ns command/selection settling interval.
    // Ignored reads do not acknowledge IRQs or access memory; one BSP owns I/O.
    for _ in 0..4 {
        unsafe { arch::inb(io.control_base) };
    }
}

fn ata_flush_with(io: &mut impl AtaControl, polls: usize) -> Result<(), StorageError> {
    wait_command_idle_with(io, polls)?;
    io.command(ATA_COMMAND_FLUSH);
    io.settle();
    wait_status_with(false, io, polls)
}

fn select_sector(io: &AtaIo, lba: u32, command: u8) -> Result<(), StorageError> {
    if lba >= 1 << 28 {
        return Err(StorageError::Device);
    }
    wait_command_idle_with(&mut AtaControlPorts(io), ATA_POLL_LIMIT)?;
    // SAFETY: one BSP owns the discovered IDE channel. Polling mode suppresses
    // device interrupts; selecting the master changes no memory ownership.
    unsafe {
        arch::outb(io.control_base, 2);
        arch::outb(ata_port(io, 6), 0xe0 | ((lba >> 24) as u8 & 0x0f));
    }
    ata_settle(io);
    // SAFETY: the selected device has settled; these bounded LBA28/count/command
    // values address one sector on the exclusively owned controller.
    unsafe {
        arch::outb(ata_port(io, 2), 1);
        arch::outb(ata_port(io, 3), lba as u8);
        arch::outb(ata_port(io, 4), (lba >> 8) as u8);
        arch::outb(ata_port(io, 5), (lba >> 16) as u8);
        arch::outb(ata_port(io, 7), command);
    }
    ata_settle(io);
    wait_drq(io)
}

/// ERR describes the preceding completed command until a new command is
/// submitted. It must not permanently prevent read-only recovery or an explicit
/// retry. Never discard BSY/DRQ or DF, and still check ERR on every new command's
/// data/completion phase with `ata_status_ready`.
fn ata_command_idle(status: u8) -> Result<bool, StorageError> {
    if status == 0 || status == u8::MAX {
        return Err(StorageError::Device);
    }
    if status & ATA_STATUS_BUSY != 0 {
        return Ok(false);
    }
    if status & ATA_STATUS_DF != 0 {
        return Err(StorageError::Device);
    }
    Ok(status & (ATA_STATUS_READY | ATA_STATUS_DRQ) == ATA_STATUS_READY)
}

fn wait_command_idle_with(io: &mut impl AtaControl, polls: usize) -> Result<(), StorageError> {
    for _ in 0..polls {
        match ata_command_idle(io.status()) {
            Ok(true) => return Ok(()),
            Ok(false) => core::hint::spin_loop(),
            Err(error) => {
                serial::println("ATA_COMMAND_ERROR phase=idle");
                return Err(error);
            }
        }
    }
    serial::println("ATA_COMMAND_TIMEOUT phase=idle");
    Err(StorageError::Device)
}

fn ata_status_ready(status: u8, data_phase: bool) -> Result<bool, StorageError> {
    if status == 0 || status == u8::MAX {
        return Err(StorageError::Device);
    }
    // While BSY is set, other status bits are not valid completion results.
    if status & ATA_STATUS_BUSY != 0 {
        return Ok(false);
    }
    if status & (ATA_STATUS_ERROR | ATA_STATUS_DF) != 0 {
        return Err(StorageError::Device);
    }
    // A non-busy device requesting data has not completed its command yet.
    Ok((status & ATA_STATUS_DRQ != 0) == data_phase)
}

fn wait_not_busy(io: &AtaIo) -> Result<(), StorageError> {
    wait_status(io, false)
}
fn wait_drq(io: &AtaIo) -> Result<(), StorageError> {
    wait_status(io, true)
}

fn wait_status(io: &AtaIo, data_phase: bool) -> Result<(), StorageError> {
    wait_status_with(data_phase, &mut AtaControlPorts(io), ATA_POLL_LIMIT)
}

fn wait_status_with(
    data_phase: bool,
    io: &mut impl AtaControl,
    polls: usize,
) -> Result<(), StorageError> {
    for _ in 0..polls {
        let status = io.status();
        match ata_status_ready(status, data_phase) {
            Ok(true) => return Ok(()),
            Ok(false) => core::hint::spin_loop(),
            Err(error) => {
                serial::print("ATA_COMMAND_ERROR phase=");
                serial::print(if data_phase { "data" } else { "complete" });
                serial::print(" status=0x");
                serial::print_hex(status as u64);
                serial::print(" error=0x");
                serial::print_hex(io.error() as u64);
                serial::println("");
                return Err(error);
            }
        }
    }
    serial::print("ATA_COMMAND_TIMEOUT phase=");
    serial::println(if data_phase { "data" } else { "complete" });
    Err(StorageError::Device)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_status_cannot_publish_stale_errors_or_complete_a_data_phase() {
        assert_eq!(
            ata_status_ready(ATA_STATUS_BUSY | ATA_STATUS_ERROR, false),
            Ok(false)
        );
        assert_eq!(
            ata_status_ready(ATA_STATUS_BUSY | ATA_STATUS_DF | ATA_STATUS_DRQ, true),
            Ok(false)
        );
        assert_eq!(ata_status_ready(0x58, false), Ok(false));
        assert_eq!(ata_status_ready(0x58, true), Ok(true));
        assert_eq!(ata_status_ready(0x50, false), Ok(true));
        assert_eq!(ata_status_ready(0x51, false), Err(StorageError::Device));
        assert_eq!(ata_status_ready(0xff, false), Err(StorageError::Device));
    }

    #[test]
    fn newest_valid_generation_wins_and_torn_slot_is_ignored() {
        assert_eq!(
            newest_valid_slot(&[
                SlotSummary {
                    generation: Some(8),
                    blank: false,
                    readable: true,
                },
                SlotSummary {
                    generation: None,
                    blank: false,
                    readable: true,
                },
            ]),
            Some(0)
        );
    }
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod commit_tests;
