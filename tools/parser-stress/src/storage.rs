//! Raw 512-byte MBRs and raw 20-KiB GFS2 slots. Short slots are zero-padded;
//! oversize slots reject. Each slot is checked both unchanged and with its
//! checksum repaired, allowing mutations to explore structural admission.
use kernel::{storage_format::*, vfs::RamVfs};

pub fn check_partitions(bytes: &[u8]) -> bool {
    let before = bytes.to_vec();
    let parsed = parse_partition(bytes);
    assert_eq!(parse_partition(bytes), parsed);
    assert_eq!(bytes, before);
    let Ok(partition) = parsed else { return false };
    assert_eq!(bytes.len(), SECTOR_BYTES);
    assert_eq!(&bytes[510..], &[0x55, 0xaa]);
    assert!(partition.start_lba > 0);
    assert!(partition.sectors > 2 * SLOT_SECTORS);
    assert!(partition.start_lba.checked_add(partition.sectors).is_some());
    let mut first = None;
    for entry in bytes[PARTITION_ENTRY_OFFSET..510].chunks_exact(PARTITION_ENTRY_BYTES) {
        let start = u32::from_le_bytes(entry[8..12].try_into().unwrap());
        let sectors = u32::from_le_bytes(entry[12..16].try_into().unwrap());
        if [0x7e, 0x7f].contains(&entry[4])
            && start != 0
            && sectors >= 81
            && start.checked_add(sectors).is_some()
        {
            first = Some((start, sectors, entry[4] == 0x7e));
            break;
        }
    }
    assert_eq!(
        first,
        Some((partition.start_lba, partition.sectors, partition.read_only))
    );
    true
}

fn namespace(vfs: &RamVfs) -> Vec<(String, kernel::vfs::NodeKind, Vec<u8>)> {
    vfs.list_root()
        .map(|node| (node.path().to_owned(), node.kind(), node.data().to_vec()))
        .collect()
}

fn check_slot(slot: &[u8; SLOT_BYTES]) -> bool {
    let before = *slot;
    let validated = validate_snapshot(slot);
    assert_eq!(validated, validate_snapshot(slot));
    let mut live = RamVfs::new();
    live.init_root();
    live.mkdir("/USER").unwrap();
    let saved = namespace(&live);
    let applied = apply_snapshot(&mut live, slot);
    assert_eq!(*slot, before);
    if validated.is_err() {
        assert!(applied.is_err());
        assert_eq!(namespace(&live), saved);
        return false;
    }
    applied.expect("validated slot fits the empty persistent namespace");
    assert_eq!(
        live.find("/USER").unwrap().kind(),
        kernel::vfs::NodeKind::Directory
    );
    assert_eq!(live.count(), saved.len() + 1 + usize::from(slot[6]));
    let mut roundtrip = [0; SLOT_BYTES];
    encode_snapshot(&live, validated.unwrap(), &mut roundtrip).unwrap();
    roundtrip[7] = RECORD_COMMITTED;
    let sum = checksum(&roundtrip);
    roundtrip[20..24].copy_from_slice(&sum.to_le_bytes());
    assert_eq!(validate_snapshot(&roundtrip), validated);
    let mut restored = RamVfs::new();
    restored.init_root();
    restored.mkdir("/USER").unwrap();
    apply_snapshot(&mut restored, &roundtrip).unwrap();
    assert_eq!(namespace(&restored), namespace(&live));
    // Exhausted and colliding destinations must reject atomically, then allow
    // reuse once the caller supplies a fresh namespace.
    let mut full = RamVfs::new();
    full.init_root();
    for i in 1..kernel::vfs::MAX_NODES {
        full.write(&format!("/F{i}"), b"kept").unwrap();
    }
    let saved = namespace(&full);
    assert!(apply_snapshot(&mut full, slot).is_err());
    assert_eq!(namespace(&full), saved);
    let saved = namespace(&live);
    assert!(apply_snapshot(&mut live, slot).is_err());
    assert_eq!(namespace(&live), saved);
    true
}

pub fn check_raw_snapshot(bytes: &[u8]) -> bool {
    bytes.try_into().is_ok_and(check_slot)
}

pub fn check_snapshots(bytes: &[u8]) -> bool {
    if bytes.len() > SLOT_BYTES {
        return false;
    }
    let mut slot = [0; SLOT_BYTES];
    slot[..bytes.len()].copy_from_slice(bytes);
    let raw = check_slot(&slot);
    let sum = checksum(&slot);
    slot[20..24].copy_from_slice(&sum.to_le_bytes());
    check_slot(&slot) || raw
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_partition_and_snapshot_cases_replay_shared_assertions() {
        for (bytes, expected) in [
            (&include_bytes!("../corpus/partitions-valid.bin")[..], true),
            (
                &include_bytes!("../corpus/partitions-read-only.bin")[..],
                true,
            ),
            (
                &include_bytes!("../corpus/partitions-overflow.bin")[..],
                false,
            ),
            (
                &include_bytes!("../corpus/partitions-too-small.bin")[..],
                false,
            ),
            (
                &include_bytes!("../corpus/partitions-bad-signature.bin")[..],
                false,
            ),
        ] {
            assert_eq!(check_partitions(bytes), expected);
        }
        for (bytes, expected) in [
            (&include_bytes!("../corpus/snapshots-valid.bin")[..], true),
            (
                &include_bytes!("../corpus/snapshots-duplicate.bin")[..],
                false,
            ),
            (
                &include_bytes!("../corpus/snapshots-missing-parent.bin")[..],
                false,
            ),
            (
                &include_bytes!("../corpus/snapshots-partial-entry.bin")[..],
                false,
            ),
            (
                &include_bytes!("../corpus/snapshots-outside-user.bin")[..],
                false,
            ),
            (
                &include_bytes!("../corpus/snapshots-directory-payload.bin")[..],
                false,
            ),
        ] {
            assert_eq!(check_snapshots(bytes), expected);
        }
        assert!(!check_snapshots(&vec![0; SLOT_BYTES + 1]));
    }
}
