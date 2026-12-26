use kernel::scoped_cell::ScopedCell;
use kernel::storage_format::*;

use kernel::{
    storage_device::SectorIo as BlockIo,
    vfs::{NodeKind, RamVfs},
};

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

const SLOT_OFFSETS: [u32; 2] = [1, 1 + SLOT_SECTORS];

pub const PERSISTENT_PATH: &str = "/USER/PERSIST.TXT";
pub const KEEP_PATH: &str = "/USER/KEEP.TXT";
pub const STATUS_PATH: &str = "/STORAGE.STATUS";
pub const TEMP_PATH: &str = kernel::session_volume::SEED;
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

struct AtaIo {
    io_base: u16,
    control_base: u16,
}

impl BlockIo for AtaIo {
    type Error = StorageError;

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
        io: &mut impl BlockIo<Error = StorageError>,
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
        io: &mut impl BlockIo<Error = StorageError>,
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

    fn flush(&mut self, io: &mut impl BlockIo<Error = StorageError>) -> Result<(), StorageError> {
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

    fn writeback(
        &mut self,
        index: usize,
        io: &mut impl BlockIo<Error = StorageError>,
    ) -> Result<(), StorageError> {
        if self.entries[index].valid && self.entries[index].dirty {
            io.write(self.entries[index].lba, &self.entries[index].data)?;
            self.entries[index].dirty = false;
            self.writebacks = self.writebacks.saturating_add(1);
        }
        Ok(())
    }
}

// One fixed region per slot. Never rewrite the selected generation's data.
// Cache comparisons are byte-exact. A checksum is never a write-skip test.
struct Payload {
    bytes: &'static mut [u8; kernel::vfs::LARGE_USER_BYTES],
    hashes: [u32; DATA_PAGES],
    known: usize,
}

impl Payload {
    fn new(bytes: &'static mut [u8; kernel::vfs::LARGE_USER_BYTES]) -> Self {
        Self {
            bytes,
            hashes: [0; DATA_PAGES],
            known: 0,
        }
    }

    fn base(partition: Partition, slot: usize) -> Result<u32, StorageError> {
        if slot >= 2 || partition.sectors < LARGE_PARTITION_SECTORS {
            return Err(StorageError::InvalidPartition);
        }
        let end = partition
            .start_lba
            .checked_add(LARGE_PARTITION_SECTORS)
            .filter(|end| *end <= 1 << 28)
            .ok_or(StorageError::InvalidPartition)?;
        Ok(end - (2 - slot as u32) * DATA_SECTORS)
    }

    fn load(
        &mut self,
        base: u32,
        length: usize,
        record: &[u8; SLOT_BYTES],
        io: &mut impl BlockIo<Error = StorageError>,
    ) -> Result<(), StorageError> {
        self.known = 0;
        let mut sector = [0; SECTOR_BYTES];
        for (i, out) in self.bytes[..length].chunks_mut(SECTOR_BYTES).enumerate() {
            io.read(base + i as u32, &mut sector)?;
            out.copy_from_slice(&sector[..out.len()]);
        }
        for (page, block) in self.bytes[..length].chunks(DATA_PAGE).enumerate() {
            let hash = data_hash(block);
            let offset = PAGE_HASHES + 4 * page;
            if record[offset..offset + 4] != hash.to_le_bytes() {
                return Err(StorageError::InvalidRecord);
            }
            self.hashes[page] = hash;
        }
        self.known = length;
        Ok(())
    }

    fn stage(
        &mut self,
        base: u32,
        vfs: &RamVfs,
        record: &mut [u8; SLOT_BYTES],
        io: &mut impl BlockIo<Error = StorageError>,
    ) -> Result<(), StorageError> {
        let old = core::mem::take(&mut self.known);
        let mut changed = [false; DATA_PAGES];
        let mut cursor = 0;
        for node in vfs
            .list_root()
            .filter(|n| kernel::path_policy::is_user_writable_path(n.path()))
        {
            let mut data = node.data();
            while !data.is_empty() {
                let page = cursor / DATA_PAGE;
                let n = data.len().min(DATA_PAGE - cursor % DATA_PAGE);
                let out = &mut self.bytes[cursor..cursor + n];
                if cursor + n > old || *out != data[..n] {
                    changed[page] = true;
                    out.copy_from_slice(&data[..n]);
                }
                cursor += n;
                data = &data[n..];
            }
        }
        for (page, block) in self.bytes[..cursor].chunks(DATA_PAGE).enumerate() {
            if changed[page] || (old != cursor && block.len() < DATA_PAGE) {
                self.hashes[page] = data_hash(block);
                for (i, bytes) in block.chunks(SECTOR_BYTES).enumerate() {
                    let mut sector = [0; SECTOR_BYTES];
                    sector[..bytes.len()].copy_from_slice(bytes);
                    io.write(base + (page * DATA_PAGE / SECTOR_BYTES + i) as u32, &sector)?;
                }
            }
            let offset = PAGE_HASHES + 4 * page;
            record[offset..offset + 4].copy_from_slice(&self.hashes[page].to_le_bytes());
        }
        // Invalidate this comparison cache on any later failure. The caller
        // orders data and metadata with the pre-publication flush.
        self.known = cursor;
        Ok(())
    }
}

struct Backing {
    live: [u8; kernel::vfs::LARGE_ARENA_BYTES],
    saved: [u8; kernel::vfs::LARGE_ARENA_BYTES],
    recovery: [u8; kernel::vfs::LARGE_ARENA_BYTES],
    slots: [[u8; kernel::vfs::LARGE_USER_BYTES]; 2],
}

static BACKING: kernel::permanent_dma::PermanentDma<Backing> =
    kernel::permanent_dma::PermanentDma::new(Backing {
        live: [0; kernel::vfs::LARGE_ARENA_BYTES],
        saved: [0; kernel::vfs::LARGE_ARENA_BYTES],
        recovery: [0; kernel::vfs::LARGE_ARENA_BYTES],
        slots: [[0; kernel::vfs::LARGE_USER_BYTES]; 2],
    });

pub struct PersistentFs {
    payloads: Option<[Payload; 2]>,
    partition: Option<Partition>,
    cache: BlockCache,
    active_slot: Option<usize>,
    active_large: bool,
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
        io: &mut impl BlockIo<Error = StorageError>,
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

    #[cfg(test)]
    fn recovery_backup(&self, vfs: &RamVfs, output: &mut [u8; SLOT_BYTES]) -> bool {
        self.backup_into(vfs, output).is_some()
    }

    pub fn backup_into(&self, vfs: &RamVfs, output: &mut [u8]) -> Option<usize> {
        let large = needs_large_record(vfs);
        let length = SLOT_BYTES + if large { vfs.user_bytes() } else { 0 };
        output.fill(0);
        let bytes = output.get_mut(..length)?;
        let (record, external) = bytes.split_first_chunk_mut::<SLOT_BYTES>()?;
        if encode_record(vfs, self.generation.max(1), record, large).is_err() {
            bytes.fill(0);
            return None;
        }
        if large {
            let mut cursor = 0;
            for node in vfs
                .list_root()
                .filter(|node| kernel::path_policy::is_user_writable_path(node.path()))
            {
                let end = cursor + node.len();
                external[cursor..end].copy_from_slice(node.data());
                cursor = end;
            }
            for (page, data) in external.chunks(DATA_PAGE).enumerate() {
                let offset = PAGE_HASHES + 4 * page;
                record[offset..offset + 4].copy_from_slice(&data_hash(data).to_le_bytes());
            }
        }
        record[7] = RECORD_COMMITTED;
        let sum = checksum(record);
        record[RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4]
            .copy_from_slice(&sum.to_le_bytes());
        if validate_transfer(bytes).is_err() {
            bytes.fill(0);
            return None;
        }
        Some(length)
    }

    /// The caller consumes its grant before entry; no writable authority escapes
    /// this synchronous operation, including after a failed device completion.
    pub fn recovery_restore(&mut self, vfs: &mut RamVfs, snapshot: &[u8]) -> RecoveryOutcome {
        with_storage(|state| {
            if state.io.io_base == 0 {
                self.read_only = true;
                self.cache.discard();
                state.buffer.fill(0);
                state.recovery_candidate.clear();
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
                state.recovery_candidate.clear();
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
        snapshot: Option<&[u8]>,
        io: &mut impl BlockIo<Error = StorageError>,
        buffer: &mut [u8; SLOT_BYTES],
        candidate: &mut RamVfs,
    ) -> RecoveryOutcome {
        self.read_only = true;
        self.cache.discard();
        candidate.clear();
        let result = self.recovery_write_candidate(vfs, snapshot, io, buffer, candidate);
        self.read_only = true;
        self.cache.discard();
        candidate.clear();
        buffer.fill(0);
        result
    }

    fn recovery_write_candidate(
        &mut self,
        vfs: &mut RamVfs,
        snapshot: Option<&[u8]>,
        io: &mut impl BlockIo<Error = StorageError>,
        buffer: &mut [u8; SLOT_BYTES],
        candidate: &mut RamVfs,
    ) -> RecoveryOutcome {
        use RecoveryOutcome as Outcome;
        let Ok(snapshot) = snapshot.map(validate_transfer).transpose() else {
            return Outcome::InvalidSnapshot;
        };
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
        if let Some((record, external)) = snapshot {
            if large_record(record)
                && (self.payloads.is_none() || partition.sectors < LARGE_PARTITION_SECTORS)
            {
                return Outcome::NamespaceFull;
            }
            // Remove the selected media's persistent paths from the private
            // namespace, retaining session/initrd data and its reserved status.
            candidate.clear();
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
            if import_record(candidate, record, external).is_err() {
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
        io: &mut impl BlockIo<Error = StorageError>,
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
        candidate.clear();
        self.cache.discard();
        result
    }

    fn read_only_candidate(
        &mut self,
        vfs: &RamVfs,
        io: &mut impl BlockIo<Error = StorageError>,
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
            summary.generation = match self.scan_slot(slot, buffer, io) {
                Ok(generation) => Some(generation),
                Err(StorageError::InvalidRecord) => None,
                Err(_) => return Outcome::IoFailure,
            };
        }
        let Some(selected) = newest_valid_slot(&slots) else {
            return Outcome::InvalidSnapshot;
        };
        // Reread from the device rather than accepting cache bytes from an
        // earlier scan; partial reads cannot expose a partial namespace.
        self.cache.discard();
        let generation = match self.scan_slot(selected, buffer, io) {
            Ok(generation) if Some(generation) == slots[selected].generation => generation,
            Err(StorageError::Device) => return Outcome::IoFailure,
            _ => return Outcome::InvalidSnapshot,
        };
        candidate.clear();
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
        if self.import_slot(selected, candidate, buffer).is_err()
            || !seed_status(candidate, b"state=readonly\nview=recovered-media")
        {
            return Outcome::NamespaceFull;
        }
        self.active_slot = Some(selected);
        self.active_large = large_record(buffer);
        Outcome::Mounted { generation }
    }

    fn unavailable() -> Self {
        Self {
            payloads: None,
            partition: None,
            cache: BlockCache::new(),
            active_slot: None,
            active_large: false,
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
        io: &mut impl BlockIo<Error = StorageError>,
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
        io: &mut impl BlockIo<Error = StorageError>,
        buffer: &mut [u8; SLOT_BYTES],
    ) -> CommitOutcome {
        let Some(partition) = self.partition else {
            return CommitOutcome::Rejected;
        };
        if self.read_only() {
            return CommitOutcome::Rejected;
        }
        let Some(generation) = self.generation.checked_add(1) else {
            return CommitOutcome::Rejected;
        };
        let large = self.active_large || needs_large_record(vfs);
        if let Some(active) = self.active_slot.filter(|_| large && !self.active_large) {
            // Check the proposed save and geometry before migrating anything.
            if self.payloads.is_none()
                || Payload::base(partition, active).is_err()
                || encode_record(vfs, generation, buffer, true).is_err()
            {
                return CommitOutcome::Rejected;
            }
            if let Err(outcome) = self.upgrade_inline(active, partition, io, buffer) {
                return outcome;
            }
        }
        let result = self.publish_generation(partition, vfs, generation, large, io, buffer);
        if result == CommitOutcome::Committed {
            serial::trace::print("PERSISTENT_COMMIT_OK generation=");
            serial::trace::print_u64(generation);
            serial::trace::print(" slot=");
            serial::trace::print_u64(self.active_slot.unwrap() as u64);
            serial::trace::println("");
        }
        result
    }

    /// Preserve the selected generation in both v4 slots before publishing
    /// different bytes. At every cut any remaining valid v3 copy is current.
    /// Only the small inline namespace is reconstructed on the coordinator stack.
    #[inline(never)]
    fn upgrade_inline(
        &mut self,
        active: usize,
        partition: Partition,
        io: &mut impl BlockIo<Error = StorageError>,
        buffer: &mut [u8; SLOT_BYTES],
    ) -> Result<(), CommitOutcome> {
        let mut previous = RamVfs::new();
        previous.init_root();
        self.cache.discard();
        if self.read_slot_with(active, buffer, io).is_err()
            || validate_snapshot(buffer) != Ok(self.generation)
            || previous.mkdir("/USER").is_err()
            || apply_snapshot_entries(&mut previous, buffer).is_err()
        {
            self.cache.discard();
            self.quarantine = Some(CommitFailure::NotPublished);
            return Err(CommitOutcome::Failed(CommitFailure::NotPublished));
        }
        for _ in 0..2 {
            let result =
                self.publish_generation(partition, &previous, self.generation, true, io, buffer);
            if result != CommitOutcome::Committed {
                previous.clear();
                return Err(result);
            }
            // Verify the new fallback before retiring the previous copy.
            self.cache.discard();
            if self.scan_slot(self.active_slot.unwrap(), buffer, io) != Ok(self.generation)
                || !large_record(buffer)
            {
                previous.clear();
                self.cache.discard();
                self.quarantine = Some(CommitFailure::NotPublished);
                return Err(CommitOutcome::Failed(CommitFailure::NotPublished));
            }
        }
        previous.clear();
        Ok(())
    }

    fn publish_generation(
        &mut self,
        partition: Partition,
        vfs: &RamVfs,
        generation: u64,
        large: bool,
        io: &mut impl BlockIo<Error = StorageError>,
        buffer: &mut [u8; SLOT_BYTES],
    ) -> CommitOutcome {
        let target = self.active_slot.map(|slot| slot ^ 1).unwrap_or(0);
        let data_base = if large {
            match Payload::base(partition, target) {
                Ok(base) if self.payloads.is_some() => Some(base),
                _ => return CommitOutcome::Rejected,
            }
        } else {
            None
        };
        if encode_record(vfs, generation, buffer, large).is_err() {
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
            if let Some(data_base) = data_base {
                self.payloads.as_mut().unwrap()[target].stage(data_base, vfs, buffer, io)?;
            }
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
            if let Some(payloads) = &mut self.payloads {
                payloads[target].known = 0;
            }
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
        self.active_large = large;
        self.generation = generation;
        CommitOutcome::Committed
    }

    fn scan_slot(
        &mut self,
        slot: usize,
        record: &mut [u8; SLOT_BYTES],
        io: &mut impl BlockIo<Error = StorageError>,
    ) -> Result<u64, StorageError> {
        self.read_slot_with(slot, record, io)?;
        let (generation, length) = validate_record(record)?;
        if large_record(record) {
            let base = Payload::base(self.partition.ok_or(StorageError::InvalidPartition)?, slot)?;
            let payloads = self
                .payloads
                .as_mut()
                .ok_or(StorageError::InvalidPartition)?;
            payloads[slot].load(base, length, record, io)?;
        }
        Ok(generation)
    }

    fn import_slot(
        &self,
        slot: usize,
        vfs: &mut RamVfs,
        record: &[u8; SLOT_BYTES],
    ) -> Result<(), StorageError> {
        if !large_record(record) {
            return apply_snapshot(vfs, record);
        }
        let data = &self
            .payloads
            .as_ref()
            .ok_or(StorageError::InvalidPartition)?[slot];
        import_record(vfs, record, &data.bytes[..data.known])
    }

    fn read_slot_with(
        &mut self,
        slot: usize,
        output: &mut [u8; SLOT_BYTES],
        io: &mut impl BlockIo<Error = StorageError>,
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
        serial::println("STORAGE_PROFILE ata-pio-legacy");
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
        let mut claim = BACKING.try_claim().expect("one mount per kernel");
        // SAFETY: the one-shot claim permanently excludes all other claimants.
        // This static never enters a DMA mapping. Only disjoint field borrows
        // escape, each with a single owner for the remaining kernel lifetime.
        let backing = unsafe { &mut *claim.as_mut_ptr() };
        state.recovery_candidate.extend(&mut backing.recovery);
        #[cfg(not(test))]
        crate::runtime::extend_rollback(&mut backing.saved);
        mount_with_backing(
            vfs,
            &mut state.io,
            &mut state.buffer,
            Some((&mut backing.live, &mut backing.slots)),
        )
    })
}

#[cfg(test)]
fn mount_device_with(
    vfs: &mut RamVfs,
    io: &mut impl BlockIo<Error = StorageError>,
    buffer: &mut [u8; SLOT_BYTES],
) -> (PersistentBootState, PersistentFs) {
    mount_with_backing(vfs, io, buffer, None)
}

type MountBacking = (
    &'static mut [u8; kernel::vfs::LARGE_ARENA_BYTES],
    &'static mut [[u8; kernel::vfs::LARGE_USER_BYTES]; 2],
);

fn mount_with_backing(
    vfs: &mut RamVfs,
    io: &mut impl BlockIo<Error = StorageError>,
    buffer: &mut [u8; SLOT_BYTES],
    backing: Option<MountBacking>,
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

    let payloads = backing
        .filter(|_| partition.sectors >= LARGE_PARTITION_SECTORS)
        .map(|(live, [left, right])| {
            vfs.extend(live);
            [Payload::new(left), Payload::new(right)]
        });
    let mut fs = PersistentFs {
        payloads,
        partition: Some(partition),
        cache,
        active_slot: None,
        active_large: false,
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
        let scanned = fs.scan_slot(slot, buffer, io);
        let readable = matches!(scanned, Ok(_) | Err(StorageError::InvalidRecord));
        if matches!(scanned, Err(StorageError::InvalidPartition)) {
            return unavailable(vfs);
        }
        *summary = SlotSummary {
            generation: scanned.ok(),
            blank: readable && buffer.iter().all(|byte| *byte == 0),
            readable,
        };
    }

    if let Some(selected) = newest_valid_slot(&summaries) {
        if fs.scan_slot(selected, buffer, io).ok() != summaries[selected].generation
            || fs.import_slot(selected, vfs, buffer).is_err()
        {
            return unavailable(vfs);
        }
        fs.active_slot = Some(selected);
        fs.active_large = large_record(buffer);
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
    io: &mut impl BlockIo<Error = StorageError>,
) -> Result<Partition, StorageError> {
    let mut mbr = [0u8; SECTOR_BYTES];
    cache.read(0, &mut mbr, io)?;
    let mut cached_mbr = [0u8; SECTOR_BYTES];
    cache.read(0, &mut cached_mbr, io)?;
    if cached_mbr != mbr {
        return Err(StorageError::Device);
    }
    parse_partition(&mbr)
}

fn newest_valid_slot(slots: &[SlotSummary; 2]) -> Option<usize> {
    match (slots[0].generation, slots[1].generation) {
        (Some(left), Some(right)) => Some(usize::from(right > left)),
        (Some(_), None) => Some(0),
        (None, Some(_)) => Some(1),
        (None, None) => None,
    }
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
    wait_status_with(false, io, polls, arch::timestamp_cycles)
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
    wait_status_with(
        data_phase,
        &mut AtaControlPorts(io),
        ATA_POLL_LIMIT,
        arch::timestamp_cycles,
    )
}

fn wait_status_with(
    data_phase: bool,
    io: &mut impl AtaControl,
    polls: usize,
    mut cycles: impl FnMut() -> u64,
) -> Result<(), StorageError> {
    for sample in 1..=polls {
        let status = io.status();
        match ata_status_ready(status, data_phase) {
            Ok(true) => return Ok(()),
            Ok(false) if !data_phase && sample < polls && sample.is_multiple_of(1024) => {
                // Give the backing store time between bursts of status reads.
                // A stalled clock must never turn a device failure into an infinite wait.
                pace_completion(&mut cycles);
            }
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

// These are cycle and work bounds on the reference VM, independent of IRQ delivery.
fn pace_completion(mut cycles: impl FnMut() -> u64) {
    let start = cycles();
    for _ in 0..65_536 {
        if cycles().wrapping_sub(start) >= 4_000_000 {
            break;
        }
        core::hint::spin_loop();
    }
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
