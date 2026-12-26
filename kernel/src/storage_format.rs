//! Allocation-free on-disk admission shared by the boot storage owner and host fuzzing.
//! Snapshot application publishes only after the private candidate is complete.

use crate::vfs::{NodeKind, RamVfs};

pub const SECTOR_BYTES: usize = 512;
pub const PARTITION_TYPE_GENOS: u8 = 0x7f;
pub const PARTITION_TYPE_GENOS_READ_ONLY: u8 = 0x7e;
pub const PARTITION_ENTRY_OFFSET: usize = 446;
pub const PARTITION_ENTRY_BYTES: usize = 16;

pub const RECORD_MAGIC: [u8; 4] = *b"GFS2";
pub const RECORD_VERSION: u16 = 3;
pub const LARGE_VERSION: u16 = 4;
pub const DATA_PAGE: usize = 4096;
pub const DATA_PAGES: usize = crate::vfs::LARGE_USER_BYTES / DATA_PAGE;
pub const DATA_SECTORS: u32 = (crate::vfs::LARGE_USER_BYTES / SECTOR_BYTES) as u32;
pub const DATA_START: u32 = 1 + 2 * SLOT_SECTORS;
pub const LARGE_PARTITION_SECTORS: u32 = DATA_START + 2 * DATA_SECTORS;
const LENGTHS: usize = 3072;
pub const PAGE_HASHES: usize = 4096;

pub fn large_record(snapshot: &[u8; SLOT_BYTES]) -> bool {
    snapshot[4..6] == LARGE_VERSION.to_le_bytes()
}

pub fn data_hash(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5u32, |hash, &b| {
        (hash ^ b as u32).wrapping_mul(0x0100_0193)
    })
}

fn external_len(snapshot: &[u8; SLOT_BYTES], index: usize) -> usize {
    let offset = LENGTHS + index * 4;
    u32::from_le_bytes(snapshot[offset..offset + 4].try_into().unwrap()) as usize
}

pub const RECORD_COMMITTED: u8 = 0xa5;
pub const RECORD_HEADER_BYTES: usize = 64;
pub const RECORD_CHECKSUM_OFFSET: usize = 20;
pub const ENTRY_HEADER_BYTES: usize = 4;
pub const SLOT_SECTORS: u32 = 40;
pub const SLOT_BYTES: usize = SLOT_SECTORS as usize * SECTOR_BYTES;

// GFS2 keeps a whole bounded snapshot. Capacity growth must not silently
// outgrow its slot or length fields; a larger provider needs its own budgets.
const _: () = {
    assert!(
        RECORD_HEADER_BYTES
            + crate::vfs::MAX_NODES * (ENTRY_HEADER_BYTES + crate::vfs::MAX_PATH_BYTES)
            <= LENGTHS
    );
    assert!(LENGTHS + 4 * crate::vfs::MAX_NODES <= PAGE_HASHES);
    assert!(PAGE_HASHES + 4 * DATA_PAGES <= SLOT_BYTES);
    assert!(crate::vfs::MAX_NODES <= u8::MAX as usize);
    assert!(crate::vfs::MAX_PATH_BYTES == genos_abi::USER_PATH_MAX);
    assert!(crate::vfs::MAX_PATH_BYTES <= u8::MAX as usize);
    assert!(crate::vfs::MAX_FILE_BYTES <= u16::MAX as usize);
    assert!(core::mem::size_of::<RamVfs>() < 32 * 1024);
    assert!(
        RECORD_HEADER_BYTES
            + crate::vfs::MAX_NODES * (ENTRY_HEADER_BYTES + crate::vfs::MAX_PATH_BYTES)
            + crate::vfs::MAX_USER_BYTES
            <= SLOT_BYTES
    );
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StorageError {
    Device,
    InvalidPartition,
    InvalidRecord,
    NoSpace,
    Vfs,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Partition {
    pub start_lba: u32,
    pub sectors: u32,
    pub read_only: bool,
}

/// Admit the first supported, nonempty MBR extent that fits both slots.
pub fn parse_partition(mbr: &[u8]) -> Result<Partition, StorageError> {
    if mbr.len() != SECTOR_BYTES {
        return Err(StorageError::InvalidPartition);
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

/// Encode an uncommitted slot; the storage publisher sets commit/checksum.
pub fn encode_snapshot(
    vfs: &RamVfs,
    generation: u64,
    output: &mut [u8; SLOT_BYTES],
) -> Result<(), StorageError> {
    encode_record(vfs, generation, output, false)
}

pub fn needs_large_record(vfs: &RamVfs) -> bool {
    vfs.user_bytes() > crate::vfs::MAX_USER_BYTES
        || vfs.list_root().any(|node| {
            crate::path_policy::is_user_writable_path(node.path())
                && node.len() > crate::vfs::MAX_FILE_BYTES
        })
}

/// V4 stores ordered paths in the existing slot, with zero inline lengths.
/// The length table and page digests are covered by the slot checksum.
pub fn encode_record(
    vfs: &RamVfs,
    generation: u64,
    output: &mut [u8; SLOT_BYTES],
    large: bool,
) -> Result<(), StorageError> {
    if !large && needs_large_record(vfs) {
        return Err(StorageError::NoSpace);
    }
    output.fill(0);
    output[..4].copy_from_slice(&RECORD_MAGIC);
    let version = if large { LARGE_VERSION } else { RECORD_VERSION };
    output[4..6].copy_from_slice(&version.to_le_bytes());
    output[7] = 0;
    output[8..16].copy_from_slice(&generation.to_le_bytes());
    let mut cursor = RECORD_HEADER_BYTES;
    let mut entries = 0u8;
    for node in vfs.list_root() {
        if !crate::path_policy::is_user_writable_path(node.path()) {
            continue;
        }
        let path = node.path().as_bytes();
        let data = if large {
            let offset = LENGTHS + entries as usize * 4;
            output[offset..offset + 4].copy_from_slice(&(node.len() as u32).to_le_bytes());
            &[][..]
        } else {
            node.data()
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

/// Check the full slot and ordered namespace before returning its generation.
pub fn validate_snapshot(snapshot: &[u8; SLOT_BYTES]) -> Result<u64, StorageError> {
    if large_record(snapshot) {
        return Err(StorageError::InvalidRecord);
    }
    validate_record(snapshot).map(|(generation, _)| generation)
}

/// This validates metadata only. An external record also needs every page
/// checked against its digest before it can participate in slot selection.
pub fn validate_record(snapshot: &[u8; SLOT_BYTES]) -> Result<(u64, usize), StorageError> {
    let large = large_record(snapshot);
    if snapshot[..4] != RECORD_MAGIC
        || (!large && u16::from_le_bytes([snapshot[4], snapshot[5]]) != RECORD_VERSION)
        || snapshot[6] == 0
        || snapshot[6] as usize > crate::vfs::MAX_NODES - 2
        || snapshot[7] != RECORD_COMMITTED
    {
        return Err(StorageError::InvalidRecord);
    }
    let used = u32::from_le_bytes(
        snapshot[16..20]
            .try_into()
            .map_err(|_| StorageError::InvalidRecord)?,
    ) as usize;
    if !(RECORD_HEADER_BYTES..=SLOT_BYTES).contains(&used) || (large && used > LENGTHS) {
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
    let mut payload = 0;
    let mut prior: [Option<(&str, NodeKind)>; crate::vfs::MAX_NODES] =
        [None; crate::vfs::MAX_NODES];
    for index in 0..snapshot[6] as usize {
        let (path, kind, data, next) = decode_entry(snapshot, cursor, used)?;
        let path = core::str::from_utf8(path).map_err(|_| StorageError::InvalidRecord)?;
        let length = if large {
            external_len(snapshot, index)
        } else {
            data.len()
        };
        if large
            && (!data.is_empty()
                || length > crate::vfs::LARGE_FILE_BYTES
                || (kind == NodeKind::Directory && length != 0))
        {
            return Err(StorageError::InvalidRecord);
        }
        payload += length;
        if payload
            > if large {
                crate::vfs::LARGE_USER_BYTES
            } else {
                crate::vfs::MAX_USER_BYTES
            }
            || !path.starts_with("/USER/")
            || !crate::path_policy::valid_absolute_path(path)
            || data.len() > crate::vfs::MAX_FILE_BYTES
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
    Ok((
        u64::from_le_bytes(snapshot[8..16].try_into().unwrap()),
        payload,
    ))
}

pub fn apply_snapshot(vfs: &mut RamVfs, snapshot: &[u8; SLOT_BYTES]) -> Result<(), StorageError> {
    apply_snapshot_entries(vfs, snapshot)
}

pub fn apply_snapshot_entries(
    vfs: &mut RamVfs,
    snapshot: &[u8; SLOT_BYTES],
) -> Result<(), StorageError> {
    validate_snapshot(snapshot)?;
    import_record(vfs, snapshot, &[])
}

/// Serial framing is one complete record followed by exactly its live pages.
pub fn validate_transfer(bytes: &[u8]) -> Result<(&[u8; SLOT_BYTES], &[u8]), StorageError> {
    let (record, external) = bytes
        .split_first_chunk::<SLOT_BYTES>()
        .ok_or(StorageError::InvalidRecord)?;
    validate_payload(record, external)?;
    Ok((record, external))
}

fn validate_payload(snapshot: &[u8; SLOT_BYTES], external: &[u8]) -> Result<(), StorageError> {
    let (_, payload) = validate_record(snapshot)?;
    let large = large_record(snapshot);
    if large {
        if external.len() != payload {
            return Err(StorageError::InvalidRecord);
        }
        for (page, bytes) in external.chunks(DATA_PAGE).enumerate() {
            let off = PAGE_HASHES + 4 * page;
            if snapshot[off..off + 4] != data_hash(bytes).to_le_bytes() {
                return Err(StorageError::InvalidRecord);
            }
        }
    }
    if !large && !external.is_empty() {
        return Err(StorageError::InvalidRecord);
    }
    Ok(())
}

/// Only newly inserted entries are visible to this operation. Unwind them
/// in reverse order on any failure without moving or replacing the arena.
pub fn import_record(
    vfs: &mut RamVfs,
    snapshot: &[u8; SLOT_BYTES],
    external: &[u8],
) -> Result<(), StorageError> {
    validate_payload(snapshot, external)?;
    let large = large_record(snapshot);
    let count = vfs.count();
    let result = (|| {
        let mut cursor = RECORD_HEADER_BYTES;
        let mut start = 0;
        for index in 0..snapshot[6] as usize {
            let (path, kind, inline, next) = decode_entry(snapshot, cursor, SLOT_BYTES)?;
            let path = core::str::from_utf8(path).map_err(|_| StorageError::InvalidRecord)?;
            if vfs.find(path).is_some() {
                return Err(StorageError::InvalidRecord);
            }
            let data = if large {
                let end = start + external_len(snapshot, index);
                let bytes = &external[start..end];
                start = end;
                bytes
            } else {
                inline
            };
            match kind {
                NodeKind::File => vfs.write(path, data),
                NodeKind::Directory => vfs.mkdir(path),
            }
            .map_err(|_| StorageError::Vfs)?;
            cursor = next;
        }
        Ok(())
    })();
    if result.is_err() {
        vfs.discard_import(count);
    }
    result
}

pub type DecodedEntry<'a> = (&'a [u8], NodeKind, &'a [u8], usize);

/// Decode one bounded entry; namespace authority is checked by validation.
pub fn decode_entry(
    snapshot: &[u8; SLOT_BYTES],
    cursor: usize,
    used: usize,
) -> Result<DecodedEntry<'_>, StorageError> {
    if used > SLOT_BYTES
        || cursor
            .checked_add(ENTRY_HEADER_BYTES)
            .is_none_or(|end| end > used)
    {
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

/// GFS2 FNV-1a with the on-disk checksum field treated as zero.
pub fn checksum(bytes: &[u8]) -> u32 {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn committed() -> [u8; SLOT_BYTES] {
        let mut vfs = RamVfs::new();
        vfs.init_root();
        vfs.mkdir("/USER").unwrap();
        vfs.mkdir("/USER/dir").unwrap();
        vfs.write("/USER/dir/file", b"payload").unwrap();
        let mut bytes = [0; SLOT_BYTES];
        encode_snapshot(&vfs, 42, &mut bytes).unwrap();
        seal(&mut bytes);
        bytes
    }

    fn seal(bytes: &mut [u8; SLOT_BYTES]) {
        bytes[7] = RECORD_COMMITTED;
        let sum = checksum(bytes);
        bytes[20..24].copy_from_slice(&sum.to_le_bytes());
    }

    fn view(vfs: &RamVfs) -> std::vec::Vec<(std::string::String, NodeKind, std::vec::Vec<u8>)> {
        vfs.list_root()
            .map(|node| (node.path().into(), node.kind(), node.data().to_vec()))
            .collect()
    }

    #[test]
    fn partition_bounds_read_only_and_first_valid_entry() {
        let mut mbr = [0; SECTOR_BYTES];
        mbr[510..].copy_from_slice(&[0x55, 0xaa]);
        for slot in 0..4 {
            let start = PARTITION_ENTRY_OFFSET + slot * PARTITION_ENTRY_BYTES;
            mbr[start + 4] = PARTITION_TYPE_GENOS_READ_ONLY;
            mbr[start + 8..start + 12].copy_from_slice(&64u32.to_le_bytes());
            mbr[start + 12..start + 16].copy_from_slice(&81u32.to_le_bytes());
            assert_eq!(
                parse_partition(&mbr),
                Ok(Partition {
                    start_lba: 64,
                    sectors: 81,
                    read_only: true
                })
            );
            for invalid in [0, u32::MAX] {
                mbr[start + 8..start + 12].copy_from_slice(&invalid.to_le_bytes());
                assert_eq!(parse_partition(&mbr), Err(StorageError::InvalidPartition));
            }
            mbr[start + 8..start + 12].copy_from_slice(&64u32.to_le_bytes());
            mbr[start + 12..start + 16].copy_from_slice(&80u32.to_le_bytes());
            assert!(parse_partition(&mbr).is_err());
            mbr[start + 4] = 0;
        }
        for len in 0..SECTOR_BYTES {
            assert!(parse_partition(&mbr[..len]).is_err());
        }
        assert!(parse_partition(&[0; SECTOR_BYTES + 1]).is_err());
    }

    #[test]
    fn malformed_committed_entries_and_checksum_reject_without_publication() {
        let original = committed();
        assert_eq!(validate_snapshot(&original), Ok(42));
        for (offset, value) in [
            (0, 0),
            (4, 255),
            (6, 0),
            (6, 31),
            (64, 255),
            (65, 255),
            (66, 1),
            (68, b'X'),
            (69, 255),
        ] {
            let mut broken = original;
            broken[offset] = value;
            seal(&mut broken);
            let mut live = RamVfs::new();
            live.init_root();
            live.mkdir("/USER").unwrap();
            live.write("/keep", b"retained").unwrap();
            let before = view(&live);
            assert!(validate_snapshot(&broken).is_err(), "offset {offset}");
            assert!(apply_snapshot(&mut live, &broken).is_err());
            assert_eq!(view(&live), before);
        }
        let mut torn = original;
        torn[SLOT_BYTES - 1] ^= 1;
        assert!(validate_snapshot(&torn).is_err());
        torn = original;
        torn[7] = 0;
        assert!(validate_snapshot(&torn).is_err());
        for used in [0u32, 63, 64, SLOT_BYTES as u32 + 1, u32::MAX] {
            let mut broken = original;
            broken[16..20].copy_from_slice(&used.to_le_bytes());
            seal(&mut broken);
            assert!(validate_snapshot(&broken).is_err());
        }
        assert!(decode_entry(&original, usize::MAX, SLOT_BYTES).is_err());
        assert!(decode_entry(&original, 0, usize::MAX).is_err());
    }

    #[test]
    fn exhausted_or_duplicate_mount_rolls_back_and_fresh_mount_reuses_codec() {
        let snapshot = committed();
        let mut live = RamVfs::new();
        live.init_root();
        live.mkdir("/USER").unwrap();
        for index in 2..crate::vfs::MAX_NODES - 1 {
            live.write(&std::format!("/file{index}"), b"retained")
                .unwrap();
        }
        // One free node admits the directory into the private candidate, but
        // the later file exhausts it. Neither partial entry may become visible.
        let before = view(&live);
        assert_eq!(apply_snapshot(&mut live, &snapshot), Err(StorageError::Vfs));
        assert_eq!(view(&live), before);
        assert!(live.find("/USER/dir").is_none());
        live = RamVfs::new();
        live.init_root();
        live.mkdir("/USER").unwrap();
        assert_eq!(apply_snapshot(&mut live, &snapshot), Ok(()));
        assert_eq!(live.read("/USER/dir/file"), Ok(&b"payload"[..]));
        let before = view(&live);
        assert!(apply_snapshot(&mut live, &snapshot).is_err());
        assert_eq!(view(&live), before);
    }

    #[test]
    fn rename_into_newer_directory_keeps_parent_and_payload_order() {
        let mut source = RamVfs::new();
        source.init_root();
        source.mkdir("/USER").unwrap();
        source.write("/USER/A", &[7; 8192]).unwrap();
        source.write("/USER/B", b"middle").unwrap();
        source.mkdir("/USER/D").unwrap();
        source.rename_file("/USER/A", "/USER/D/A", false).unwrap();
        source.write("/USER/C", b"last").unwrap();
        source.rename_file("/USER/C", "/USER/B", true).unwrap();
        assert_eq!(source.read("/USER/D/A").unwrap(), &[7; 8192]);
        assert_eq!(source.read("/USER/B").unwrap(), b"last");
        let mut bytes = [0; SLOT_BYTES];
        encode_snapshot(&source, 7, &mut bytes).unwrap();
        seal(&mut bytes);
        let mut target = RamVfs::new();
        target.init_root();
        target.mkdir("/USER").unwrap();
        apply_snapshot(&mut target, &bytes).unwrap();
        assert_eq!(view(&target), view(&source));
    }

    #[test]
    fn maximum_node_and_file_snapshot_round_trips() {
        let mut source = RamVfs::new();
        source.init_root();
        source.mkdir("/USER").unwrap();
        for index in 2..crate::vfs::MAX_NODES {
            source
                .write(
                    &std::format!("/USER/F{index}"),
                    &[index as u8; crate::vfs::MAX_FILE_BYTES][..match index {
                        2 | 3 => 8192,
                        4 => 997,
                        _ => 1,
                    }],
                )
                .unwrap();
        }
        let mut bytes = [0; SLOT_BYTES];
        encode_snapshot(&source, u64::MAX, &mut bytes).unwrap();
        seal(&mut bytes);
        assert_eq!(validate_snapshot(&bytes), Ok(u64::MAX));
        let mut target = RamVfs::new();
        target.init_root();
        target.mkdir("/USER").unwrap();
        apply_snapshot(&mut target, &bytes).unwrap();
        assert_eq!(view(&target), view(&source));
    }
}
