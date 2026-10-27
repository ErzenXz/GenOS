//! Unmounted littlefs candidate. This owns C state/caches and bounded host-tested
//! file slots; it is not the runtime's `/USER` provider or a disk-format upgrade.

use core::{
    cell::UnsafeCell,
    ffi::c_void,
    marker::PhantomPinned,
    pin::Pin,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{
    process_handle::ProcessKey,
    storage_device::{
        BlockAdapter, BlockOperation, CommandCounts, SectorIo, MAX_OPERATION_COMMANDS,
    },
};

pub const MAX_FILE_BYTES: usize = 1 << 20;
pub const MAX_PATH_BYTES: usize = 255;
pub const MAX_DEPTH: usize = 32;
pub const MAX_IO_BYTES: usize = 4096;
pub const MAX_ENTRIES: u32 = 1024;
pub const MAX_TOTAL_BYTES: u32 = 32 * 1024 * 1024;
pub const FILE_SLOTS: usize = 16;
pub const OWNER_FILE_SLOTS: usize = 4;
const C_STATE_BYTES: usize = 32 * 1024;
// Boot-lifetime identity sequence, shared by every candidate mount. A storage
// address or per-mount sequence can repeat after disposal and restore stale IDs.
static NEXT_FILE_ID: AtomicU64 = AtomicU64::new(1);

fn allocate_id(sequence: &AtomicU64) -> Result<u64, Error> {
    sequence
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
            (next != 0 && next < u64::MAX).then(|| next + 1)
        })
        .map_err(|_| Error::NoSpace)
}

type ReadCallback = unsafe extern "C" fn(*mut c_void, u32, u32, *mut u8, u32) -> i32;
type ProgramCallback = unsafe extern "C" fn(*mut c_void, u32, u32, *const u8, u32) -> i32;
type EraseCallback = unsafe extern "C" fn(*mut c_void, u32) -> i32;
type SyncCallback = unsafe extern "C" fn(*mut c_void) -> i32;

// SAFETY: growth/growth.h defines these exact C signatures. All opaque objects
// are initialized in pinned, 16-byte-aligned storage before use. The shim's static
// assertions bound its size/alignment, caches and slots. No C pointer escapes.
unsafe extern "C" {
    fn gfs_size() -> usize;
    fn gfs_alignment() -> usize;
    fn gfs_init(state: *mut c_void, blocks: u32) -> i32;
    fn gfs_bind(
        state: *mut c_void,
        context: *mut c_void,
        read: ReadCallback,
        program: ProgramCallback,
        erase: EraseCallback,
        sync: SyncCallback,
    );
    fn gfs_format(state: *mut c_void) -> i32;
    fn gfs_mount(state: *mut c_void) -> i32;
    fn gfs_usage(
        state: *mut c_void,
        entry_limit: u32,
        byte_limit: u32,
        entries: *mut u32,
        bytes: *mut u32,
    ) -> i32;
    fn gfs_unmount(state: *mut c_void) -> i32;
    fn gfs_open(state: *mut c_void, slot: u32, path: *const u8, flags: u32) -> i32;
    fn gfs_read_at(state: *mut c_void, slot: u32, offset: u32, data: *mut u8, len: u32) -> i32;
    fn gfs_write_at(state: *mut c_void, slot: u32, offset: u32, data: *const u8, len: u32) -> i32;
    fn gfs_sync_file(state: *mut c_void, slot: u32) -> i32;
    fn gfs_dispose_file(state: *mut c_void, slot: u32) -> i32;
    fn gfs_remove(state: *mut c_void, path: *const u8) -> i32;
    fn gfs_mkdir(state: *mut c_void, path: *const u8) -> i32;
    fn gfs_stat(state: *mut c_void, path: *const u8, kind: *mut u32, size: *mut u32) -> i32;
    fn gfs_dir_at(
        state: *mut c_void,
        path: *const u8,
        cursor: u32,
        name: *mut u8,
        kind: *mut u32,
        size: *mut u32,
    ) -> i32;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidPath,
    InvalidArgument,
    Authority,
    NoSpace,
    Busy,
    ReadOnly,
    Quarantined,
    Provider(i32),
}

/// Separate from console text and the legacy 64-byte ABI. ASCII, canonical,
/// case-sensitive candidate paths are checked before constructing a C string.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Path {
    bytes: [u8; MAX_PATH_BYTES + 1],
    len: u8,
}

impl Path {
    pub fn new(path: &str) -> Result<Self, Error> {
        if path.is_empty() || path.len() > MAX_PATH_BYTES || !path.starts_with('/') {
            return Err(Error::InvalidPath);
        }
        if path != "/" {
            let mut depth = 0;
            for name in path[1..].split('/') {
                depth += 1;
                if depth > MAX_DEPTH
                    || name.is_empty()
                    || name == "."
                    || name == ".."
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                {
                    return Err(Error::InvalidPath);
                }
            }
        }
        let mut bytes = [0; MAX_PATH_BYTES + 1];
        bytes[..path.len()].copy_from_slice(path.as_bytes());
        Ok(Self {
            bytes,
            len: path.len() as u8,
        })
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len as usize]).expect("checked ASCII path")
    }
}

/// C retains pointers to its configuration, file objects and caches. Pinning is
/// mandatory until unmount/disposal; neither safe access nor Drop can move them.
#[repr(C, align(16))]
pub struct Storage {
    // C retains aliases into this state. Access through shared UnsafeCell
    // references avoids retagging the backing object through fresh &mut borrows.
    opaque: UnsafeCell<[u8; C_STATE_BYTES]>,
    _pin: PhantomPinned,
}

impl Storage {
    pub const fn new() -> Self {
        Self {
            opaque: UnsafeCell::new([0; C_STATE_BYTES]),
            _pin: PhantomPinned,
        }
    }
}

impl Default for Storage {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileId {
    slot: u8,
    generation: u64,
}

#[derive(Clone, Copy)]
struct OpenFile {
    owner: ProcessKey,
    generation: u64,
    path: Path,
    writable: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenMode {
    Read,
    ReadWrite,
    CreateNew,
    Truncate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Metadata {
    pub directory: bool,
    pub bytes: u32,
}

/// Logical data bytes and all non-root namespace entries, including empty
/// files/directories. These policy limits do not reserve physical free blocks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Quotas {
    pub entries: u32,
    pub bytes: u32,
}

impl Default for Quotas {
    fn default() -> Self {
        Self {
            entries: MAX_ENTRIES,
            bytes: MAX_TOTAL_BYTES,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Usage {
    pub entries: u32,
    pub bytes: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectoryEntry {
    pub name: [u8; 256],
    pub metadata: Metadata,
}

/// The caller supplies an independently selected disposable candidate region.
/// Mount never formats on failure. This API is a coordinator interface, not a
/// userspace capability or durable per-owner quota implementation.
pub struct Provider<'s, 'd, D: SectorIo> {
    storage: Pin<&'s mut Storage>,
    adapter: &'d mut BlockAdapter<D>,
    files: [Option<OpenFile>; FILE_SLOTS],
    mounted: bool,
    poisoned: bool,
    last_counts: CommandCounts,
    command_limit: u32,
    quotas: Quotas,
    usage: Usage,
}

impl<'s, 'd, D: SectorIo> Provider<'s, 'd, D> {
    fn prepare(
        storage: Pin<&'s mut Storage>,
        adapter: &'d mut BlockAdapter<D>,
    ) -> Result<Self, Error> {
        let mut provider = Self {
            storage,
            adapter,
            files: [None; FILE_SLOTS],
            mounted: false,
            poisoned: false,
            last_counts: CommandCounts::default(),
            command_limit: MAX_OPERATION_COMMANDS,
            quotas: Quotas::default(),
            usage: Usage::default(),
        };
        // SAFETY: no previous Provider can coexist with this exclusive pinned
        // borrow. C only initializes its own bounded opaque region, not Rust's
        // pin marker. Initialization itself performs no I/O.
        let initialized = unsafe {
            gfs_size() <= C_STATE_BYTES
                && gfs_alignment() <= core::mem::align_of::<Storage>()
                && gfs_init(provider.raw(), provider.adapter.blocks()) == 0
        };
        if initialized {
            Ok(provider)
        } else {
            Err(Error::InvalidArgument)
        }
    }

    /// Destructive initialization is explicit and never called by mount. The
    /// caller must authorize disposal of every byte in this candidate region.
    pub fn format(
        storage: Pin<&'s mut Storage>,
        adapter: &'d mut BlockAdapter<D>,
    ) -> Result<(), Error> {
        if adapter.read_only() {
            return Err(Error::ReadOnly);
        }
        let mut provider = Self::prepare(storage, adapter)?;
        provider.call(true, |raw| {
            // SAFETY: call binds the exclusive operation context to initialized
            // pinned state; the callback region is exactly the caller's adapter.
            unsafe { gfs_format(raw) }
        })?;
        Ok(())
    }

    pub fn mount(
        storage: Pin<&'s mut Storage>,
        adapter: &'d mut BlockAdapter<D>,
    ) -> Result<Self, Error> {
        Self::mount_with_quotas(storage, adapter, Quotas::default())
    }

    /// Smaller policies are useful for bounded deployments. Remount recounts
    /// media and refuses an existing namespace exceeding the selected limits;
    /// neither counters nor policy are silently persisted as filesystem data.
    pub fn mount_with_quotas(
        storage: Pin<&'s mut Storage>,
        adapter: &'d mut BlockAdapter<D>,
        quotas: Quotas,
    ) -> Result<Self, Error> {
        if quotas.entries == 0 || quotas.entries > MAX_ENTRIES || quotas.bytes > MAX_TOTAL_BYTES {
            return Err(Error::InvalidArgument);
        }
        Self::mount_prepared(Self::prepare(storage, adapter)?, quotas)
    }

    fn mount_prepared(mut provider: Self, quotas: Quotas) -> Result<Self, Error> {
        provider.quotas = quotas;
        let mut usage = Usage::default();
        let mut mounted = false;
        // Mount and recount share one sector-command budget. Failed recounts
        // still unmount through Drop; C closes all traversal objects first.
        let result = provider.call(false, |raw| {
            // SAFETY: initialized pinned state, synchronous callbacks and local
            // outputs remain live. The bounded C scan retains no output pointer
            // and closes every directory on all exits without mutation.
            unsafe {
                let result = gfs_mount(raw);
                if result < 0 {
                    return result;
                }
                mounted = true;
                gfs_usage(
                    raw,
                    quotas.entries,
                    quotas.bytes,
                    &mut usage.entries,
                    &mut usage.bytes,
                )
            }
        });
        provider.mounted = mounted;
        result?;
        provider.usage = usage;
        Ok(provider)
    }

    fn raw(&mut self) -> *mut c_void {
        // Pin preserves the C object's address. Shared access to UnsafeCell
        // preserves C's retained config/cache/list aliases across calls; a fresh
        // &mut reference to backing bytes would invalidate those aliases.
        // The Provider's exclusive pinned borrow still serializes all C access.
        self.storage.as_ref().get_ref().opaque.get().cast()
    }

    fn call(
        &mut self,
        mutation: bool,
        operation: impl FnOnce(*mut c_void) -> i32,
    ) -> Result<i32, Error> {
        self.call_checked(mutation, |raw| (operation(raw), mutation))
    }

    fn call_checked(
        &mut self,
        mutation: bool,
        operation: impl FnOnce(*mut c_void) -> (i32, bool),
    ) -> Result<i32, Error> {
        if self.poisoned || self.adapter.quarantined() {
            return Err(Error::Quarantined);
        }
        if mutation && self.adapter.read_only() {
            return Err(Error::ReadOnly);
        }
        let raw = self.raw();
        let mut guard = self
            .adapter
            .operation(self.command_limit)
            .map_err(|_| Error::Quarantined)?;
        // SAFETY: C calls these monomorphized callbacks synchronously using this
        // exclusive guard's stable address. All caches/file buffers are pinned C
        // storage. The shim neither re-enters nor retains the context after unbind.
        unsafe {
            gfs_bind(
                raw,
                core::ptr::from_mut(&mut guard).cast(),
                read::<D>,
                program::<D>,
                erase::<D>,
                sync::<D>,
            )
        };
        let (result, admitted) = operation(raw);
        let flushed = !admitted || result < 0 || guard.sync().is_ok();
        self.last_counts = guard.counts();
        // SAFETY: callback functions still match the initialized config. Clearing
        // the context before releasing the guard prevents a later stale callback;
        // the shim refuses null contexts. Binding itself performs no I/O.
        unsafe {
            gfs_bind(
                raw,
                core::ptr::null_mut(),
                read::<D>,
                program::<D>,
                erase::<D>,
                sync::<D>,
            )
        };
        drop(guard);
        if !flushed
            || self.adapter.quarantined()
            || result == -5
            || result == -84
            || (admitted && result < 0)
        {
            self.poisoned = true;
        }
        if !flushed {
            return Err(Error::Provider(-5));
        }
        if result < 0 {
            Err(Error::Provider(result))
        } else {
            Ok(result)
        }
    }

    pub fn last_counts(&self) -> CommandCounts {
        self.last_counts
    }
    pub fn quarantined(&self) -> bool {
        self.poisoned || self.adapter.quarantined()
    }
    pub fn open_count(&self) -> usize {
        self.files.iter().flatten().count()
    }

    /// Counters describe acknowledged mutations only. After an unknown outcome
    /// they cannot be used for admission/reporting until a fresh mount recounts.
    pub fn usage(&self) -> Result<Usage, Error> {
        if self.quarantined() {
            Err(Error::Quarantined)
        } else {
            Ok(self.usage)
        }
    }

    pub fn metadata(&mut self, path: Path) -> Result<Metadata, Error> {
        let (mut kind, mut size) = (0, 0);
        self.call(false, |raw| {
            // SAFETY: checked NUL-terminated path and writable local u32 outputs
            // outlive the synchronous C call. No output pointers are retained.
            unsafe { gfs_stat(raw, path.bytes.as_ptr(), &mut kind, &mut size) }
        })?;
        Ok(Metadata {
            directory: kind == 2,
            bytes: size,
        })
    }

    pub fn directory_entry(
        &mut self,
        path: Path,
        cursor: u32,
    ) -> Result<Option<DirectoryEntry>, Error> {
        if cursor > 1024 {
            return Err(Error::InvalidArgument);
        }
        let mut entry = DirectoryEntry {
            name: [0; 256],
            metadata: Metadata {
                directory: false,
                bytes: 0,
            },
        };
        let mut kind = 0;
        let result = self.call(false, |raw| {
            // SAFETY: checked C path, full 256-byte output name and u32 outputs
            // remain live and exclusively writable for this bounded call.
            unsafe {
                gfs_dir_at(
                    raw,
                    path.bytes.as_ptr(),
                    cursor,
                    entry.name.as_mut_ptr(),
                    &mut kind,
                    &mut entry.metadata.bytes,
                )
            }
        })?;
        entry.metadata.directory = kind == 2;
        Ok((result != 0).then_some(entry))
    }

    pub fn mkdir(&mut self, path: Path) -> Result<(), Error> {
        self.admit_entry()?;
        self.call(true, |raw| {
            // SAFETY: checked C path remains live for this synchronous operation.
            unsafe { gfs_mkdir(raw, path.bytes.as_ptr()) }
        })?;
        self.usage.entries += 1;
        Ok(())
    }

    fn admit_entry(&self) -> Result<(), Error> {
        self.usage()?;
        if self.adapter.read_only() {
            return Err(Error::ReadOnly);
        }
        if self.usage.entries == self.quotas.entries {
            return Err(Error::NoSpace);
        }
        Ok(())
    }

    pub fn remove(&mut self, path: Path) -> Result<(), Error> {
        if self.files.iter().flatten().any(|file| file.path == path) {
            return Err(Error::Busy);
        }
        let (mut kind, mut size) = (0, 0);
        self.call_checked(true, |raw| {
            // SAFETY: checked C path and live local metadata outputs. Preflight
            // and removal share one budget; open conflicts were rejected above.
            unsafe {
                let status = gfs_stat(raw, path.bytes.as_ptr(), &mut kind, &mut size);
                if status < 0 {
                    return (status, false);
                }
                (gfs_remove(raw, path.bytes.as_ptr()), true)
            }
        })?;
        self.usage.entries -= 1;
        if kind == 1 {
            self.usage.bytes -= size;
        }
        Ok(())
    }

    pub fn open(&mut self, owner: ProcessKey, path: Path, mode: OpenMode) -> Result<FileId, Error> {
        if owner.incarnation == 0 {
            return Err(Error::Authority);
        }
        if self
            .files
            .iter()
            .flatten()
            .filter(|file| file.owner == owner)
            .count()
            >= OWNER_FILE_SLOTS
        {
            return Err(Error::NoSpace);
        }
        let slot = self
            .files
            .iter()
            .position(Option::is_none)
            .ok_or(Error::NoSpace)?;
        if self.files.iter().flatten().any(|file| file.path == path) {
            return Err(Error::Busy);
        }
        let writable = mode != OpenMode::Read;
        if writable && self.adapter.read_only() {
            return Err(Error::ReadOnly);
        }
        if mode == OpenMode::CreateNew {
            self.admit_entry()?;
        }
        let generation = allocate_id(&NEXT_FILE_ID)?;
        let flags = match mode {
            OpenMode::Read => 1,
            OpenMode::ReadWrite => 3,
            OpenMode::CreateNew => 3 | 0x100 | 0x200,
            OpenMode::Truncate => 3 | 0x400,
        };
        let mut reclaimed = 0;
        let result = self.call_checked(writable, |raw| {
            if mode == OpenMode::Truncate {
                let mut kind = 0;
                // SAFETY: checked path and live local outputs. Preflight shares
                // the open/sync operation budget; no mutation has been admitted.
                let status =
                    unsafe { gfs_stat(raw, path.bytes.as_ptr(), &mut kind, &mut reclaimed) };
                if status < 0 {
                    return (status, false);
                }
            }
            // SAFETY: admitted unused slot, checked path and known flag values.
            // The shim owns the file config/cache for the complete open lifetime.
            let opened = unsafe { gfs_open(raw, slot as u32, path.bytes.as_ptr(), flags) };
            if opened < 0 {
                return (opened, writable);
            }
            if writable {
                // SAFETY: successful open installed this slot. Sync acknowledges
                // creation/truncation before publication of the Rust handle.
                (unsafe { gfs_sync_file(raw, slot as u32) }, true)
            } else {
                (0, false)
            }
        });
        if let Err(error) = result {
            // SAFETY: disposal accepts an unused or partially opened slot and
            // marks the file ERRED before pinned upstream close, which unlinks
            // the static cache without calling sync or any device callback.
            unsafe { gfs_dispose_file(self.raw(), slot as u32) };
            return Err(error);
        }
        if mode == OpenMode::CreateNew {
            self.usage.entries += 1;
        } else if mode == OpenMode::Truncate {
            self.usage.bytes -= reclaimed;
        }
        self.files[slot] = Some(OpenFile {
            owner,
            generation,
            path,
            writable,
        });
        Ok(FileId {
            slot: slot as u8,
            generation,
        })
    }

    fn file(&self, owner: ProcessKey, id: FileId, write: bool) -> Result<OpenFile, Error> {
        self.files
            .get(id.slot as usize)
            .copied()
            .flatten()
            .filter(|file| {
                file.owner == owner && file.generation == id.generation && (!write || file.writable)
            })
            .ok_or(Error::Authority)
    }

    pub fn read_at(
        &mut self,
        owner: ProcessKey,
        id: FileId,
        offset: usize,
        output: &mut [u8],
    ) -> Result<usize, Error> {
        self.file(owner, id, false)?;
        if offset > MAX_FILE_BYTES {
            return Err(Error::InvalidArgument);
        }
        if output.is_empty() {
            return Ok(0);
        }
        let count = output.len().min(MAX_IO_BYTES);
        self.call(false, |raw| {
            // SAFETY: authority names a live C slot; the bounded output buffer
            // is borrowed exclusively through the complete synchronous call.
            unsafe {
                gfs_read_at(
                    raw,
                    id.slot as u32,
                    offset as u32,
                    output.as_mut_ptr(),
                    count as u32,
                )
            }
        })
        .map(|count| count as usize)
    }

    /// Returns only a synchronously synced prefix, at most 4 KiB and never past
    /// the 1 MiB candidate file cap. Failure has unknown outcome and no count.
    pub fn write_at(
        &mut self,
        owner: ProcessKey,
        id: FileId,
        offset: usize,
        input: &[u8],
    ) -> Result<usize, Error> {
        let file = self.file(owner, id, true)?;
        if offset > MAX_FILE_BYTES {
            return Err(Error::InvalidArgument);
        }
        if input.is_empty() {
            return Ok(0);
        }
        let count = input.len().min(MAX_IO_BYTES).min(MAX_FILE_BYTES - offset);
        if count == 0 {
            return Err(Error::NoSpace);
        }
        let remaining = self.quotas.bytes - self.usage.bytes;
        let mut extension = 0;
        let written = self.call_checked(true, |raw| {
            let (mut kind, mut size) = (0, 0);
            // SAFETY: the checked path and local outputs outlive the C call.
            // Admission and write share one command budget; stat cannot reset it.
            let status = unsafe { gfs_stat(raw, file.path.bytes.as_ptr(), &mut kind, &mut size) };
            if status < 0 {
                return (status, false);
            }
            if offset > size as usize {
                return (-22, false);
            }
            let count = count.min(size as usize - offset + remaining as usize);
            if count == 0 {
                return (-28, false);
            }
            // SAFETY: live writable slot, checked offset and bounded borrowed
            // input. The core's cache owns copied bytes after this call.
            let written = unsafe {
                gfs_write_at(
                    raw,
                    id.slot as u32,
                    offset as u32,
                    input.as_ptr(),
                    count as u32,
                )
            };
            if written < 0 {
                return (written, true);
            }
            extension = (offset + written as usize).saturating_sub(size as usize) as u32;
            // SAFETY: the same live slot is synced before any progress is
            // acknowledged. A failed sync must not become a positive count.
            let synced = unsafe { gfs_sync_file(raw, id.slot as u32) };
            (if synced < 0 { synced } else { written }, true)
        })?;
        self.usage.bytes += extension;
        Ok(written as usize)
    }

    pub fn close(&mut self, owner: ProcessKey, id: FileId) -> Result<(), Error> {
        self.file(owner, id, false)?;
        self.dispose(id.slot as usize);
        Ok(())
    }

    fn dispose(&mut self, slot: usize) {
        // SAFETY: this exclusive provider owns the admitted slot. The shim only
        // removes it from littlefs's intrusive list and clears its owned state;
        // pinned upstream close skips sync under ERRED and performs no I/O.
        unsafe { gfs_dispose_file(self.raw(), slot as u32) };
        self.files[slot] = None;
    }

    /// Coordinator lifecycle hook, idempotent for exit/fault/kill/cancellation.
    /// Only handles/caches are reclaimed; synced files survive creator exit.
    pub fn release_owner(&mut self, owner: ProcessKey) -> usize {
        let mut count = 0;
        for slot in 0..FILE_SLOTS {
            if self.files[slot].is_some_and(|file| file.owner == owner) {
                self.dispose(slot);
                count += 1;
            }
        }
        count
    }
}

impl<D: SectorIo> Drop for Provider<'_, '_, D> {
    fn drop(&mut self) {
        for slot in 0..FILE_SLOTS {
            if self.files[slot].is_some() {
                self.dispose(slot);
            }
        }
        if self.mounted {
            // SAFETY: all file slots were disposed without I/O. The pinned core
            // remains live and unmount only deinitializes static caches; context
            // is already null. No save or format occurs on error/ordinary Drop.
            unsafe { gfs_unmount(self.raw()) };
            self.mounted = false;
        }
    }
}

unsafe extern "C" fn read<D: SectorIo>(
    context: *mut c_void,
    block: u32,
    offset: u32,
    buffer: *mut u8,
    length: u32,
) -> i32 {
    if context.is_null() || buffer.is_null() || length == 0 || length > 4096 {
        return -5;
    }
    // SAFETY: call binds this exact monomorphized guard for this synchronous
    // callback only. C supplies an exclusive live cache buffer of length bytes;
    // the adapter checks geometry/alignment before device I/O or output copying.
    let result = unsafe {
        (&mut *context.cast::<BlockOperation<'_, D>>()).read(
            block,
            offset,
            core::slice::from_raw_parts_mut(buffer, length as usize),
        )
    };
    if result.is_ok() {
        0
    } else {
        -5
    }
}

unsafe extern "C" fn program<D: SectorIo>(
    context: *mut c_void,
    block: u32,
    offset: u32,
    buffer: *const u8,
    length: u32,
) -> i32 {
    if context.is_null() || buffer.is_null() || length == 0 || length > 4096 {
        return -5;
    }
    // SAFETY: the same scoped-context invariant as read; C lends its initialized
    // cache immutably for this callback, never overlapping a mutable Rust borrow.
    let result = unsafe {
        (&mut *context.cast::<BlockOperation<'_, D>>()).program(
            block,
            offset,
            core::slice::from_raw_parts(buffer, length as usize),
        )
    };
    if result.is_ok() {
        0
    } else {
        -5
    }
}

unsafe extern "C" fn erase<D: SectorIo>(context: *mut c_void, block: u32) -> i32 {
    if context.is_null() {
        return -5;
    }
    // SAFETY: call exclusively owns the live guard. littlefs chooses a free
    // block; the adapter checks its range and accounts all eight sector writes.
    let result = unsafe { (&mut *context.cast::<BlockOperation<'_, D>>()).erase(block) };
    if result.is_ok() {
        0
    } else {
        -5
    }
}

unsafe extern "C" fn sync<D: SectorIo>(context: *mut c_void) -> i32 {
    if context.is_null() {
        return -5;
    }
    // SAFETY: the bound guard remains exclusively borrowed and live until call
    // clears the C context. Adapter sync accounts and checks the device flush.
    let result = unsafe { (&mut *context.cast::<BlockOperation<'_, D>>()).sync() };
    if result.is_ok() {
        0
    } else {
        -5
    }
}

#[cfg(test)]
#[path = "growth_provider_tests.rs"]
mod tests;
