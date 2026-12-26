//! Offline, bounded GFS2 image export and read-only restore. Neither operation
//! replaces an existing name or modifies the source image.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{
    inspect_filesystem_bytes, valid_genos_partition, DATA_IMAGE_BYTES, PARTITION_TYPE_GENOS,
    PARTITION_TYPE_GENOS_READ_ONLY,
};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Point {
    Created,
    HalfWritten,
    Written,
    Synced,
    Verified,
    Published,
    Unlinked,
    DirectorySynced,
}

pub(super) fn transfer(source: &Path, destination: &Path, restore: bool) -> Result<(), String> {
    transfer_with(source, destination, restore, |_| Ok(()))?;
    println!(
        "{} published: {} (source preserved)",
        if restore {
            "read-only GFS2 restore"
        } else {
            "GFS2 backup/export"
        },
        destination.display()
    );
    Ok(())
}

pub(super) fn read_image(path: &Path) -> Result<Vec<u8>, String> {
    // Avoid opening special files such as FIFOs. Source names, like the parent
    // directory, must remain under exclusive offline ownership during transfer.
    if !fs::metadata(path)
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("GFS2 transfer requires a regular image".into());
    }
    let input = File::open(path).map_err(|error| error.to_string())?;
    let metadata = input.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() > DATA_IMAGE_BYTES as u64 {
        return Err("GFS2 transfer requires a regular image of at most 8 MiB".into());
    }
    // Bound the read as well as the metadata check, including accidental growth
    // between them. The caller still requires exclusive offline source access.
    let mut bytes = Vec::new();
    input
        .take(DATA_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > DATA_IMAGE_BYTES || bytes.len() % 512 != 0 {
        return Err("GFS2 transfer image exceeds its budget or has a partial sector".into());
    }
    let report = inspect_filesystem_bytes(&bytes)?;
    if report.valid_slots.is_empty() {
        return Err("refusing GFS2 transfer: no valid GFS2 snapshot".into());
    }
    Ok(bytes)
}

fn transfer_with(
    source: &Path,
    destination: &Path,
    restore: bool,
    mut checkpoint: impl FnMut(Point) -> Result<(), String>,
) -> Result<(), String> {
    // This early check is diagnostic only; hard_link below provides the atomic
    // no-replace check even if a destination appears during preparation.
    match fs::symlink_metadata(destination) {
        Ok(_) => return Err("GFS2 transfer destination already exists; choose a new path".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    let mut bytes = read_image(source)?;
    if restore {
        bytes = read_only_bytes(bytes)?;
    }
    publish_checked(destination, &bytes, read_image, &mut checkpoint)
}

/// Apply the same independently checked host/guest partition policy to both
/// restore publication and selection admission.
pub(super) fn read_only_bytes(mut bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let (start, sectors) = valid_genos_partition(&bytes)?;
    let entry = (0..4)
        .map(|index| 446 + index * 16)
        .find(|offset| {
            matches!(
                bytes[*offset + 4],
                PARTITION_TYPE_GENOS | PARTITION_TYPE_GENOS_READ_ONLY
            ) && u32::from_le_bytes(bytes[*offset + 8..*offset + 12].try_into().unwrap()) as usize
                == start
                && u32::from_le_bytes(bytes[*offset + 12..*offset + 16].try_into().unwrap())
                    as usize
                    == sectors
        })
        .ok_or("selected GenOS partition is absent")?;
    // Guest MBR discovery cannot yet check the device's sector count.
    // Refuse an earlier entry it could select while the host rejected it
    // as out-of-image, rather than promise recovery of a different view.
    for offset in (446..entry).step_by(16) {
        let start = u32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().unwrap());
        let sectors = u32::from_le_bytes(bytes[offset + 12..offset + 16].try_into().unwrap());
        if matches!(
            bytes[offset + 4],
            PARTITION_TYPE_GENOS | PARTITION_TYPE_GENOS_READ_ONLY
        ) && start > 0
            && sectors > (crate::SLOT_SECTORS * 2) as u32
            && start.checked_add(sectors).is_some()
        {
            return Err("refusing restore: host and guest partition selection differ".into());
        }
    }
    bytes[entry + 4] = PARTITION_TYPE_GENOS_READ_ONLY;
    Ok(bytes)
}

pub(super) fn publish_checked(
    destination: &Path,
    bytes: &[u8],
    readback: impl Fn(&Path) -> Result<Vec<u8>, String>,
    checkpoint: &mut impl FnMut(Point) -> Result<(), String>,
) -> Result<(), String> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // Create-new ownership matters: cleanup must never remove somebody else's
    // temporary file, even on a name collision after a previous process exit.
    let (temporary, mut output) =
        create_temporary(parent, || NEXT_TEMP.fetch_add(1, Ordering::Relaxed))?;
    let mut published = false;
    let result = (|| {
        checkpoint(Point::Created)?;
        let half = bytes.len() / 2;
        output
            .write_all(&bytes[..half])
            .map_err(|error| error.to_string())?;
        checkpoint(Point::HalfWritten)?;
        output
            .write_all(&bytes[half..])
            .map_err(|error| error.to_string())?;
        checkpoint(Point::Written)?;
        output.sync_all().map_err(|error| error.to_string())?;
        checkpoint(Point::Synced)?;
        // Compare all bytes, including the inactive generation and unrelated
        // sectors. Reopening and decoding alone would miss valid-but-wrong data.
        if readback(&temporary)? != bytes {
            return Err("offline publication failed exact readback".into());
        }
        checkpoint(Point::Verified)?;
        // A same-directory hard link publishes the already synced inode without
        // overwriting any existing file, directory, symlink or source alias.
        fs::hard_link(&temporary, destination).map_err(|error| error.to_string())?;
        published = true;
        checkpoint(Point::Published)?;
        fs::remove_file(&temporary).map_err(|error| error.to_string())?;
        checkpoint(Point::Unlinked)?;
        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| error.to_string())?;
        checkpoint(Point::DirectorySynced)
    })();
    drop(output);
    let _ = fs::remove_file(&temporary);
    result.map_err(|error| {
        if published {
            format!("offline publication acknowledgement uncertain; inspect the destination before retrying: {error}")
        } else {
            error
        }
    })
}

fn create_temporary(
    parent: &Path,
    mut next: impl FnMut() -> u64,
) -> Result<(std::path::PathBuf, File), String> {
    for _ in 0..16 {
        let sequence = next();
        let temporary = parent.join(format!(".genos-transfer-{}-{sequence}", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temporary) {
            Ok(output) => return Ok((temporary, output)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("GFS2 temporary-name budget exhausted".into())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        snapshot_checksum, InspectedEntry, PARTITION_START_LBA, SLOT_BYTES, SLOT_OFFSETS,
        SNAPSHOT_HEADER_BYTES,
    };
    use std::{env, path::PathBuf, process::Command};

    const POINTS: [Point; 8] = [
        Point::Created,
        Point::HalfWritten,
        Point::Written,
        Point::Synced,
        Point::Verified,
        Point::Published,
        Point::Unlinked,
        Point::DirectorySynced,
    ];

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let directory = env::temp_dir().join(format!(
                "genos-transfer-test-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&directory).unwrap();
            Self(directory)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
        fn no_temporary(&self) {
            assert!(!fs::read_dir(&self.0).unwrap().any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".genos-transfer-")
            }));
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn snapshot(generation: u64, payload: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; SLOT_BYTES];
        bytes[..4].copy_from_slice(b"GFS2");
        bytes[4..6].copy_from_slice(&3u16.to_le_bytes());
        bytes[6] = 3;
        bytes[7] = 0xa5;
        bytes[8..16].copy_from_slice(&generation.to_le_bytes());
        let mut cursor = SNAPSHOT_HEADER_BYTES;
        for (path, kind, data) in [
            ("/USER/Dir", 2, &b""[..]),
            ("/USER/Dir/Mixed.bin", 1, payload),
            ("/USER/Empty", 1, &b""[..]),
        ] {
            bytes[cursor] = path.len() as u8;
            bytes[cursor + 1] = kind;
            bytes[cursor + 2..cursor + 4].copy_from_slice(&(data.len() as u16).to_le_bytes());
            cursor += 4;
            bytes[cursor..cursor + path.len()].copy_from_slice(path.as_bytes());
            cursor += path.len();
            bytes[cursor..cursor + data.len()].copy_from_slice(data);
            cursor += data.len();
        }
        bytes[16..20].copy_from_slice(&(cursor as u32).to_le_bytes());
        let checksum = snapshot_checksum(&bytes);
        bytes[20..24].copy_from_slice(&checksum.to_le_bytes());
        bytes
    }

    pub(crate) fn image() -> Vec<u8> {
        let mut bytes = vec![0; DATA_IMAGE_BYTES];
        bytes[450] = PARTITION_TYPE_GENOS;
        bytes[454..458].copy_from_slice(&(PARTITION_START_LBA as u32).to_le_bytes());
        bytes[458..462].copy_from_slice(
            &((DATA_IMAGE_BYTES / 512 - PARTITION_START_LBA) as u32).to_le_bytes(),
        );
        bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
        for (slot, generation, payload) in [(0, 40, &b"old"[..]), (1, 41, &b"\0new\xff\n"[..])] {
            let start = (PARTITION_START_LBA + SLOT_OFFSETS[slot]) * 512;
            bytes[start..start + SLOT_BYTES].copy_from_slice(&snapshot(generation, payload));
        }
        // Unrelated disk bytes must survive whole-image backup too.
        bytes[DATA_IMAGE_BYTES - 1] = 0x7c;
        bytes
    }

    fn recovered(bytes: &[u8]) -> (usize, u64, Vec<InspectedEntry>) {
        let selected = inspect_filesystem_bytes(bytes)
            .unwrap()
            .valid_slots
            .into_iter()
            .max_by_key(|slot| (slot.generation, std::cmp::Reverse(slot.slot)))
            .unwrap();
        (selected.slot, selected.generation, selected.entries)
    }

    fn expected(source: &[u8], restore: bool) -> Vec<u8> {
        let mut bytes = source.to_vec();
        if restore {
            bytes[450] = PARTITION_TYPE_GENOS_READ_ONLY;
        }
        bytes
    }

    #[test]
    fn backup_restore_preserve_exact_generations_and_recovered_snapshot() {
        let fixture = Fixture::new();
        let source = fixture.path("source.img");
        let mut bytes = image();
        for case in 0..4 {
            if case == 1 {
                // A damaged newer generation must not be exported as selected data.
                let start = (PARTITION_START_LBA + SLOT_OFFSETS[1]) * 512;
                bytes[start + 100] ^= 1;
            } else if case == 2 {
                // Ties choose slot zero, even with different payloads.
                for (slot, offset) in SLOT_OFFSETS.iter().enumerate() {
                    let start = (PARTITION_START_LBA + offset) * 512;
                    bytes[start..start + SLOT_BYTES]
                        .copy_from_slice(&snapshot(50, if slot == 0 { b"zero" } else { b"one" }));
                }
            } else if case == 3 {
                // Read-only export does not need generation counter space.
                let start = (PARTITION_START_LBA + SLOT_OFFSETS[0]) * 512;
                bytes[start..start + SLOT_BYTES].copy_from_slice(&snapshot(u64::MAX, b"maximum"));
                bytes[450] = PARTITION_TYPE_GENOS_READ_ONLY;
            }
            fs::write(&source, &bytes).unwrap();
            let backup = fixture.path(&format!("backup-{case}.img"));
            transfer(&source, &backup, false).unwrap();
            let restored = fixture.path(&format!("restore-{case}.img"));
            transfer(&backup, &restored, true).unwrap();
            assert_eq!(fs::read(&source).unwrap(), bytes);
            assert_eq!(fs::read(&backup).unwrap(), bytes);
            let output = fs::read(&restored).unwrap();
            assert_eq!(output, expected(&bytes, true));
            assert_eq!(recovered(&output), recovered(&bytes));
            assert_eq!(recovered(&output).0, if case < 2 { 1 - case } else { 0 });
        }
        fixture.no_temporary();
    }

    #[test]
    fn publication_failures_preserve_source_cleanup_and_retry_outcomes() {
        let fixture = Fixture::new();
        let source = fixture.path("source.img");
        let bytes = image();
        fs::write(&source, &bytes).unwrap();
        for restore in [false, true] {
            for (index, fault) in POINTS.iter().enumerate() {
                let destination = fixture.path(&format!("{restore}-{index}.img"));
                for _ in 0..2 {
                    let result = transfer_with(&source, &destination, restore, |point| {
                        if point == *fault {
                            Err("injected I/O failure".into())
                        } else {
                            Ok(())
                        }
                    });
                    assert!(result.is_err());
                    assert_eq!(fs::read(&source).unwrap(), bytes);
                    if index >= 5 {
                        let output = fs::read(&destination).unwrap();
                        assert_eq!(output, expected(&bytes, restore));
                        assert_eq!(recovered(&output), recovered(&bytes));
                    } else {
                        assert!(!destination.exists());
                    }
                    fixture.no_temporary();
                }
                if index < 5 {
                    transfer(&source, &destination, restore).unwrap();
                }
                assert_eq!(fs::read(&destination).unwrap(), expected(&bytes, restore));
            }
        }
    }

    #[test]
    fn invalid_oversized_missing_and_existing_paths_are_preserved() {
        let fixture = Fixture::new();
        let source = fixture.path("source.img");
        let destination = fixture.path("destination.img");
        assert!(transfer(&source, &destination, false).is_err());
        for bytes in [vec![], vec![0; 512], image()] {
            let mut bytes = bytes;
            if bytes.len() == DATA_IMAGE_BYTES {
                for slot in SLOT_OFFSETS {
                    let start = (PARTITION_START_LBA + slot) * 512;
                    bytes[start + 4] = 4; // Unknown versions are never forced to v3.
                }
            }
            fs::write(&source, &bytes).unwrap();
            assert!(transfer(&source, &destination, false).is_err());
            assert_eq!(fs::read(&source).unwrap(), bytes);
            assert!(!destination.exists());
        }
        File::create(&source)
            .unwrap()
            .set_len(DATA_IMAGE_BYTES as u64 + 512)
            .unwrap();
        assert!(transfer(&source, &destination, false)
            .unwrap_err()
            .contains("8 MiB"));
        let mut partial = image();
        partial.pop();
        fs::write(&source, partial).unwrap();
        assert!(transfer(&source, &destination, false).is_err());
        fs::write(&source, image()).unwrap();
        assert!(transfer(&source, &source, true).is_err());
        fs::write(&destination, b"keep existing data").unwrap();
        assert!(transfer(&source, &destination, true).is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"keep existing data");
        fixture.no_temporary();
    }

    #[test]
    fn destination_race_and_readback_corruption_refuse_publication() {
        let fixture = Fixture::new();
        let source = fixture.path("source.img");
        let destination = fixture.path("destination.img");
        fs::write(&source, image()).unwrap();
        assert!(transfer_with(&source, &destination, false, |point| {
            if point == Point::Verified {
                fs::write(&destination, b"concurrent owner").unwrap();
            }
            Ok(())
        })
        .is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"concurrent owner");
        fs::remove_file(&destination).unwrap();
        assert!(transfer_with(&source, &destination, false, |point| {
            if point == Point::Synced {
                let temporary = fs::read_dir(&fixture.0)
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .find(|path| {
                        path.file_name()
                            .unwrap()
                            .to_string_lossy()
                            .starts_with(".genos-transfer-")
                    })
                    .unwrap();
                // Both snapshots still decode: semantic validation alone
                // cannot detect changing unrelated disk bytes on readback.
                let mut wrong = image();
                wrong[DATA_IMAGE_BYTES - 1] ^= 1;
                assert!(inspect_filesystem_bytes(&wrong).is_ok());
                fs::write(temporary, wrong).unwrap();
            }
            Ok(())
        })
        .is_err());
        assert!(!destination.exists());
        fixture.no_temporary();
    }

    #[test]
    fn restore_marks_the_selected_valid_partition_read_only() {
        let fixture = Fixture::new();
        let source = fixture.path("source.img");
        let destination = fixture.path("destination.img");
        let mut bytes = image();
        let entry = bytes[446..462].to_vec();
        bytes[462..478].copy_from_slice(&entry);
        // The first entry shares the LBA but is too small to be selected.
        bytes[458..462].copy_from_slice(&1u32.to_le_bytes());
        fs::write(&source, &bytes).unwrap();
        transfer(&source, &destination, true).unwrap();
        let mut expected = bytes.clone();
        expected[466] = PARTITION_TYPE_GENOS_READ_ONLY;
        assert_eq!(fs::read(&destination).unwrap(), expected);
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert_eq!(recovered(&expected), recovered(&bytes));
        fs::remove_file(&destination).unwrap();
        // Guest discovery admits this out-of-image first partition; the host
        // skips it. Refuse restore rather than select different data.
        bytes[458..462].copy_from_slice(&(DATA_IMAGE_BYTES as u32).to_le_bytes());
        fs::write(&source, &bytes).unwrap();
        assert!(transfer(&source, &destination, true)
            .unwrap_err()
            .contains("selection differ"));
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert!(!destination.exists());
    }

    #[test]
    fn temporary_name_exhaustion_preserves_other_owners_and_reclaims_own_name() {
        let fixture = Fixture::new();
        let names: Vec<_> = (0..16)
            .map(|index| fixture.path(&format!(".genos-transfer-{}-{index}", std::process::id())))
            .collect();
        for path in &names {
            fs::write(path, b"other owner").unwrap();
        }
        let mut sequence = 0;
        let mut next = || {
            let value = sequence;
            sequence += 1;
            value
        };
        assert!(create_temporary(&fixture.0, &mut next)
            .unwrap_err()
            .contains("budget exhausted"));
        assert_eq!(sequence, 16);
        for path in &names {
            assert_eq!(fs::read(path).unwrap(), b"other owner");
        }
        fs::remove_file(&names[3]).unwrap();
        let (path, output) = create_temporary(&fixture.0, || 3).unwrap();
        assert_eq!(path, names[3]);
        drop(output);
        fs::remove_file(path).unwrap();
        for path in names.into_iter().filter(|path| path.exists()) {
            assert_eq!(fs::read(&path).unwrap(), b"other owner");
        }
    }

    #[cfg(unix)]
    #[test]
    fn aliases_symlinks_directories_and_fifo_sources_are_refused() {
        use std::os::unix::fs::symlink;
        let fixture = Fixture::new();
        let source = fixture.path("source.img");
        let destination = fixture.path("destination.img");
        let bytes = image();
        fs::write(&source, &bytes).unwrap();
        for dangling in [false, true] {
            symlink(
                if dangling {
                    fixture.path("missing.img")
                } else {
                    source.clone()
                },
                &destination,
            )
            .unwrap();
            assert!(transfer(&source, &destination, true).is_err());
            assert!(fs::symlink_metadata(&destination)
                .unwrap()
                .file_type()
                .is_symlink());
            fs::remove_file(&destination).unwrap();
        }
        fs::hard_link(&source, &destination).unwrap();
        assert!(transfer(&source, &destination, true).is_err());
        fs::remove_file(&destination).unwrap();
        fs::create_dir(&destination).unwrap();
        assert!(transfer(&source, &destination, true).is_err());
        assert!(destination.is_dir());
        fs::remove_dir(&destination).unwrap();
        assert!(transfer(&fixture.0, &destination, false).is_err());
        let fifo = fixture.path("fifo");
        assert!(Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success());
        assert!(transfer(&fifo, &destination, false).is_err());
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert!(!destination.exists());
        fixture.no_temporary();
    }

    // Invoked in a child harness so exit skips Rust cleanup, like process loss.
    #[test]
    fn interrupted_transfer_child() {
        let Some(directory) = env::var_os("GENOS_TRANSFER_CHILD") else {
            return;
        };
        let directory = Path::new(&directory);
        let index: usize = env::var("GENOS_TRANSFER_POINT").unwrap().parse().unwrap();
        let restore = env::var("GENOS_TRANSFER_RESTORE").unwrap() == "true";
        transfer_with(
            &directory.join("source.img"),
            &directory.join("destination.img"),
            restore,
            |point| {
                if point == POINTS[index] {
                    std::process::exit(73);
                }
                Ok(())
            },
        )
        .unwrap();
        panic!("interruption checkpoint was not reached");
    }

    #[test]
    fn process_interruption_at_each_step_recovers_complete_snapshot() {
        for restore in [false, true] {
            for (index, _) in POINTS.iter().enumerate() {
                let fixture = Fixture::new();
                let source = fixture.path("source.img");
                let destination = fixture.path("destination.img");
                let bytes = image();
                fs::write(&source, &bytes).unwrap();
                // Repeat loss during recovery/preparation. Published names refuse
                // a retry instead of replacing an unacknowledged complete image.
                for attempt in 0..2 {
                    let status = Command::new(env::current_exe().unwrap())
                        .args([
                            "--exact",
                            "storage_transfer::tests::interrupted_transfer_child",
                        ])
                        .env("GENOS_TRANSFER_CHILD", &fixture.0)
                        .env("GENOS_TRANSFER_POINT", index.to_string())
                        .env("GENOS_TRANSFER_RESTORE", restore.to_string())
                        .output()
                        .unwrap()
                        .status;
                    if attempt == 0 || index < 5 {
                        assert_eq!(status.code(), Some(73));
                    } else {
                        assert!(!status.success());
                    }
                    assert_eq!(fs::read(&source).unwrap(), bytes);
                    if index >= 5 {
                        let output = fs::read(&destination).unwrap();
                        assert_eq!(output, expected(&bytes, restore));
                        assert_eq!(recovered(&output), recovered(&bytes));
                    } else {
                        assert!(!destination.exists());
                    }
                }
                if index < 5 {
                    transfer(&source, &destination, restore).unwrap();
                }
                assert_eq!(
                    recovered(&fs::read(&destination).unwrap()),
                    recovered(&bytes)
                );
                // Orphan preparation files are never candidates for recovery.
                // They remain available for explicit offline inspection/removal.
            }
        }
    }
}
