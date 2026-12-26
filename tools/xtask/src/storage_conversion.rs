//! Canonical separate-image conversion. Both slots hold the same recovered
//! namespace so a legacy reader cannot select an older inline generation.
use crate::{
    inspect_filesystem_bytes, snapshot_checksum, storage_manifest::Manifest, storage_transfer,
    InspectedSlot, DATA_IMAGE_BYTES, PARTITION_START_LBA, PARTITION_TYPE_GENOS_READ_ONLY,
    SLOT_BYTES, SLOT_OFFSETS, SNAPSHOT_HEADER_BYTES,
};
use std::path::Path;

pub(super) fn selected(bytes: &[u8]) -> Result<InspectedSlot, String> {
    inspect_filesystem_bytes(bytes)?
        .valid_slots
        .into_iter()
        .max_by_key(|slot| (slot.generation, std::cmp::Reverse(slot.slot)))
        .ok_or_else(|| "no valid GFS2 generation".into())
}

fn encode(source: &InspectedSlot, large: bool) -> Result<Vec<u8>, String> {
    let manifest = Manifest::from_entries(&source.entries)?;
    if !large {
        let errors = manifest.downgrade_refusals();
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
    }
    if !(1..=30).contains(&source.entries.len())
        || source.entries.iter().any(|e| e.path.len() > 64)
        || source.entries.iter().map(|e| e.data.len()).sum::<usize>() > 2 << 20
    {
        return Err("GFS2 target quota exceeded".into());
    }
    let mut record = vec![0; SLOT_BYTES];
    record[..4].copy_from_slice(b"GFS2");
    record[4] = if large { 4 } else { 3 };
    record[6] = source.entries.len() as u8;
    record[7] = 0xa5;
    record[8..16].copy_from_slice(&source.generation.to_le_bytes());
    let mut cursor = SNAPSHOT_HEADER_BYTES;
    let mut payload = Vec::new();
    for (i, entry) in source.entries.iter().enumerate() {
        record[cursor] = entry.path.len() as u8;
        record[cursor + 1] = if entry.directory { 2 } else { 1 };
        if large {
            let offset = 3072 + 4 * i;
            record[offset..offset + 4].copy_from_slice(&(entry.data.len() as u32).to_le_bytes());
            payload.extend_from_slice(&entry.data);
        } else {
            record[cursor + 2..cursor + 4]
                .copy_from_slice(&(entry.data.len() as u16).to_le_bytes());
        }
        cursor += 4;
        record[cursor..cursor + entry.path.len()].copy_from_slice(entry.path.as_bytes());
        cursor += entry.path.len();
        if !large {
            record[cursor..cursor + entry.data.len()].copy_from_slice(&entry.data);
            cursor += entry.data.len();
        }
    }
    record[16..20].copy_from_slice(&(cursor as u32).to_le_bytes());
    for (page, bytes) in payload.chunks(4096).enumerate() {
        let offset = 4096 + 4 * page;
        let hash = bytes.iter().fold(0x811c_9dc5u32, |hash, &b| {
            (hash ^ b as u32).wrapping_mul(0x0100_0193)
        });
        record[offset..offset + 4].copy_from_slice(&hash.to_le_bytes());
    }
    let sum = snapshot_checksum(&record);
    record[20..24].copy_from_slice(&sum.to_le_bytes());
    let mut image = vec![0; DATA_IMAGE_BYTES];
    image[450] = PARTITION_TYPE_GENOS_READ_ONLY;
    image[454..458].copy_from_slice(&(PARTITION_START_LBA as u32).to_le_bytes());
    image[458..462]
        .copy_from_slice(&((DATA_IMAGE_BYTES / 512 - PARTITION_START_LBA) as u32).to_le_bytes());
    image[510..512].copy_from_slice(&[0x55, 0xaa]);
    for (slot, offset) in SLOT_OFFSETS.iter().enumerate() {
        let start = (PARTITION_START_LBA + offset) * 512;
        image[start..start + SLOT_BYTES].copy_from_slice(&record);
        let start = (PARTITION_START_LBA + 81 + slot * 4096) * 512;
        image[start..start + payload.len()].copy_from_slice(&payload);
    }
    let slots = inspect_filesystem_bytes(&image)?.valid_slots;
    if slots.len() != 2
        || slots.iter().any(|s| {
            s.generation != source.generation
                || s.entries != source.entries
                || s.version != record[4]
        })
    {
        return Err("converted generations differ from source".into());
    }
    Ok(image)
}

pub(super) fn publish(
    source: &InspectedSlot,
    destination: &Path,
    large: bool,
    checkpoint: &mut impl FnMut(storage_transfer::Point) -> Result<(), String>,
) -> Result<(), String> {
    let bytes = encode(source, large)?;
    storage_transfer::publish_checked(
        destination,
        &bytes,
        storage_transfer::read_image,
        checkpoint,
    )
}

pub(super) fn convert(source: &Path, destination: &Path, large: bool) -> Result<(), String> {
    let bytes = storage_transfer::read_only_bytes(storage_transfer::read_image(source)?)?;
    let slot = selected(&bytes)?;
    publish(&slot, destination, large, &mut |_| Ok(()))?;
    println!(
        "Published read-only GFS2 v{} generation {}. Source retained.",
        if large { 4 } else { 3 },
        slot.generation
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        storage_selection,
        storage_transfer::{tests::image, Point},
    };
    use std::fs;

    #[test]
    fn upgrade_and_downgrade_select_two_complete_generations_without_stale_inline_data() {
        let temp = tempfile::tempdir().unwrap();
        let path = |name| temp.path().join(name);
        let source = image();
        fs::write(path("source"), &source).unwrap();
        convert(&path("source"), &path("v4"), true).unwrap();
        convert(&path("v4"), &path("v3"), false).unwrap();
        for (from, to, versions) in [("source", "v4", "3 4"), ("v4", "v3", "4 3")] {
            let bytes = fs::read(path(to)).unwrap();
            assert_eq!(bytes[450], PARTITION_TYPE_GENOS_READ_ONLY);
            let slots = inspect_filesystem_bytes(&bytes).unwrap().valid_slots;
            assert_eq!(slots.len(), 2);
            for slot in slots {
                assert_eq!(slot.version, if to == "v4" { 4 } else { 3 });
                assert_eq!(slot.generation, 41);
                assert_eq!(slot.entries, selected(&source).unwrap().entries);
            }
            let record = path(versions);
            storage_selection::select(&path(from), &path(to), &record).unwrap();
            assert!(fs::read_to_string(&record)
                .unwrap()
                .starts_with(&format!("GENOS-SELECTION 2\nGFS2 {versions}\n")));
            assert_eq!(
                storage_selection::resolve(&record).unwrap(),
                path(to).canonicalize().unwrap()
            );
            assert!(convert(&path(from), &path(to), true).is_err());
            assert_eq!(fs::read(path(to)).unwrap(), bytes);
        }
        assert_eq!(fs::read(path("source")).unwrap(), source);
    }

    #[test]
    fn full_conversion_requires_both_pages_and_refuses_lossy_downgrade() {
        let mut source = selected(&image()).unwrap();
        source.entries[1].data = vec![0x88; 1 << 20];
        source.entries[2].data = vec![0xfe; 1 << 20];
        let mut bytes = encode(&source, true).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let input = temp.path().join("large");
        let output = temp.path().join("small");
        fs::write(&input, &bytes).unwrap();
        let error = convert(&input, &output, false).unwrap_err();
        assert!(error.contains("17 KiB") && error.matches("8192").count() == 2);
        assert!(!output.exists());
        assert_eq!(fs::read(&input).unwrap(), bytes);
        bytes[(PARTITION_START_LBA + 81 + 4096) * 512 - 1] ^= 1;
        assert_eq!(selected(&bytes).unwrap().slot, 1);
        bytes[(PARTITION_START_LBA + 81 + 8192) * 512 - 1] ^= 1;
        assert!(selected(&bytes).is_err());
        source.entries[2].data.push(1);
        assert!(encode(&source, true).is_err());
    }

    #[test]
    fn interrupted_conversion_resumes_only_from_retained_source_or_verified_publication() {
        let source = selected(&image()).unwrap();
        for large in [false, true] {
            let expected = encode(&source, large).unwrap();
            for cut in [
                Point::Created,
                Point::HalfWritten,
                Point::Written,
                Point::Synced,
                Point::Verified,
                Point::Published,
                Point::Unlinked,
                Point::DirectorySynced,
            ] {
                let temp = tempfile::tempdir().unwrap();
                let output = temp.path().join("out");
                assert!(publish(&source, &output, large, &mut |at| if at == cut {
                    Err("cut".into())
                } else {
                    Ok(())
                })
                .is_err());
                let published = matches!(
                    cut,
                    Point::Published | Point::Unlinked | Point::DirectorySynced
                );
                assert_eq!(
                    fs::read_dir(temp.path()).unwrap().count(),
                    usize::from(published)
                );
                assert_eq!(
                    publish(&source, &output, large, &mut |_| Ok(())).is_ok(),
                    !published
                );
                assert_eq!(fs::read(&output).unwrap(), expected);
            }
        }
    }
}
