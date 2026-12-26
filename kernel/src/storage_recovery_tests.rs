//! The guest recovery backend uses production publication ordering and media
//! selection; these faults do not substitute a separate restore implementation.
use super::*;

fn upload(fs: &PersistentFs) -> [u8; SLOT_BYTES] {
    let mut bytes = [0; SLOT_BYTES];
    assert!(fs.recovery_backup(&contents(b'c'), &mut bytes));
    bytes
}

fn recover(
    fs: &mut PersistentFs,
    live: &mut RamVfs,
    snapshot: Option<&[u8; SLOT_BYTES]>,
    disk: &mut Disk,
) -> RecoveryOutcome {
    let mut scratch = [0x55; SLOT_BYTES];
    let mut candidate = contents(b'x');
    let result = fs.recovery_write_with(
        live,
        snapshot.map(|record| &record[..]),
        disk,
        &mut scratch,
        &mut candidate,
    );
    assert!(fs.read_only());
    assert!(scratch.iter().all(|byte| *byte == 0));
    assert_eq!(candidate.count(), 0);
    assert!(fs
        .cache
        .entries
        .iter()
        .all(|entry| !entry.valid && !entry.dirty));
    result
}

#[test]
fn backup_encodes_all_paths_kinds_bytes_and_rejects_empty_namespace() {
    let fs = mounted_fs();
    let mut original = contents(b'c');
    original.mkdir("/USER/NEST").unwrap();
    original.write("/USER/NEST/EMPTY", b"").unwrap();
    original
        .write("/USER/NEST/BINARY", &[0, 0xff, 0x80])
        .unwrap();
    let mut bytes = [0; SLOT_BYTES];
    assert!(fs.recovery_backup(&original, &mut bytes));
    assert_eq!(validate_snapshot(&bytes), Ok(2));
    let mut restored = namespace();
    apply_snapshot_entries(&mut restored, &bytes).unwrap();
    assert_eq!(restored.read("/USER/NEST/BINARY"), Ok(&[0, 0xff, 0x80][..]));
    assert_eq!(restored.read("/USER/NEST/EMPTY"), Ok(&b""[..]));
    assert_eq!(
        restored.find("/USER/NEST").unwrap().kind(),
        NodeKind::Directory
    );
    assert_eq!(restored.read(TEMP_PATH), Ok(TEMP_PAYLOAD));
    assert!(!fs.recovery_backup(&namespace(), &mut bytes));
    assert!(bytes.iter().all(|byte| *byte == 0));
}

#[test]
fn restore_and_repair_preserve_session_and_publish_complete_readonly_views() {
    let mut disk = baseline(false);
    let mut fs = mounted_fs();
    let snapshot = upload(&fs);
    let mut live = contents(b'b');
    live.write("/USER/STALE", b"remove on restore").unwrap();
    live.write("/TMP/EXTRA", b"keep session").unwrap();
    assert_eq!(
        recover(&mut fs, &mut live, Some(&snapshot), &mut disk),
        RecoveryOutcome::Restored { generation: 3 }
    );
    assert!(live.find("/USER/STALE").is_none());
    assert_eq!(live.read("/TMP/EXTRA"), Ok(&b"keep session"[..]));
    assert_contents(&live, b'c');
    assert_eq!(
        live.read(STATUS_PATH),
        Ok(&b"state=readonly\nview=recovered-media"[..])
    );
    disk.power_cut();
    let (_, _, reopened) = production_mount(&mut disk);
    assert_contents(&reopened, b'c');
    // Repeated recovery grants stay bounded and use fresh media state rather
    // than a stale active-slot/generation left by an earlier mount.
    for generation in 4..12 {
        assert_eq!(
            recover(&mut fs, &mut live, None, &mut disk),
            RecoveryOutcome::Repaired { generation }
        );
        assert_contents(&live, b'c');
    }
}

#[test]
fn every_recovery_publication_failure_retains_source_and_selects_complete_old_or_new() {
    for repair in [false, true] {
        for write_through in [false, true] {
            let mut baseline = baseline(write_through);
            if repair {
                // Repair starts with exactly one trusted generation and a
                // corrupt inactive slot, rather than an ordinary healthy commit.
                baseline.media[2][100] ^= 1;
                baseline.power_cut();
            }
            let snapshot = upload(&mounted_fs());
            let mut probe = baseline.clone();
            let mut probe_fs = mounted_fs();
            let mut live = contents(b'b');
            recover(
                &mut probe_fs,
                &mut live,
                (!repair).then_some(&snapshot),
                &mut probe,
            );
            let operations = probe.operations.len();
            assert!(operations > 40);
            for operation in 0..operations {
                for effect in [Effect::Before, Effect::After, Effect::Torn(127)] {
                    let mut disk = baseline.clone();
                    let mut fs = mounted_fs();
                    let mut live = contents(b'b');
                    let source = snapshot;
                    // The selected slot is never the recovery write target.
                    let selected = disk.media[42..82].to_vec();
                    disk.failure = Some((operation, effect));
                    let result = recover(
                        &mut fs,
                        &mut live,
                        (!repair).then_some(&snapshot),
                        &mut disk,
                    );
                    assert!(
                        matches!(result, RecoveryOutcome::Failed(_)),
                        "{operation}: {effect:?}"
                    );
                    assert_contents(&live, b'b');
                    assert_eq!(snapshot, source);
                    assert_eq!(disk.media[42..82], selected);
                    disk.power_cut();
                    let (_, mounted, reopened) = production_mount(&mut disk);
                    assert!(mounted.generation == 2 || mounted.generation == 3);
                    assert_contents(
                        &reopened,
                        if !repair && mounted.generation == 3 {
                            b'c'
                        } else {
                            b'b'
                        },
                    );
                    let next = mounted.generation + 1;
                    // A fresh grant can retry after the uncertain operation.
                    assert_eq!(
                        recover(&mut fs, &mut live, Some(&snapshot), &mut disk),
                        RecoveryOutcome::Restored { generation: next }
                    );
                    assert_contents(&live, b'c');
                }
            }
        }
    }
}

#[test]
fn recovery_refuses_each_unreadable_sector_readonly_media_and_bad_upload_without_writes() {
    let original = baseline(false);
    let snapshot = upload(&mounted_fs());
    for lba in core::iter::once(0).chain(2..82) {
        let mut disk = original.clone();
        disk.read_failure.push(lba);
        let mut fs = mounted_fs();
        let mut live = contents(b'b');
        assert_eq!(
            recover(&mut fs, &mut live, Some(&snapshot), &mut disk),
            RecoveryOutcome::IoFailure
        );
        assert!(disk.operations.is_empty());
        assert_contents(&live, b'b');
        disk.read_failure.clear();
        assert_eq!(
            recover(&mut fs, &mut live, Some(&snapshot), &mut disk),
            RecoveryOutcome::Restored { generation: 3 }
        );
    }
    for case in 0..5 {
        let mut disk = original.clone();
        let mut invalid = snapshot;
        let expected = match case {
            0 => {
                disk.media[0][450] = PARTITION_TYPE_GENOS_READ_ONLY;
                RecoveryOutcome::ReadOnly
            }
            1 => {
                invalid[100] ^= 1;
                RecoveryOutcome::InvalidSnapshot
            }
            2 => {
                for sector in &mut disk.media[2..82] {
                    sector.fill(0);
                }
                RecoveryOutcome::InvalidSnapshot
            }
            3 => {
                disk.media[0][510] = 0;
                RecoveryOutcome::Unavailable
            }
            _ => {
                for sector in &mut disk.media[2..82] {
                    sector.fill(0xff);
                }
                RecoveryOutcome::InvalidSnapshot
            }
        };
        disk.power_cut();
        let unchanged = disk.media.clone();
        let mut fs = mounted_fs();
        let mut live = contents(b'b');
        assert_eq!(
            recover(&mut fs, &mut live, Some(&invalid), &mut disk),
            expected
        );
        assert!(disk.operations.is_empty());
        assert_eq!(disk.media, unchanged);
        assert_contents(&live, b'b');
    }
}

#[test]
fn recovery_generation_and_namespace_exhaustion_leave_no_partial_candidate() {
    let mut disk = baseline(false);
    let full = raw_snapshot(
        &[
            (PERSISTENT_PATH, NodeKind::File, &[b'b'; 512]),
            (KEEP_PATH, NodeKind::File, KEEP_PAYLOAD),
        ],
        u64::MAX,
    );
    for (index, bytes) in full.chunks_exact(SECTOR_BYTES).enumerate() {
        disk.media[42 + index].copy_from_slice(bytes);
    }
    disk.power_cut();
    let mut fs = mounted_fs();
    let snapshot = upload(&fs);
    let mut live = contents(b'b');
    assert_eq!(
        recover(&mut fs, &mut live, Some(&snapshot), &mut disk),
        RecoveryOutcome::GenerationExhausted
    );
    assert!(disk.operations.is_empty());
    assert_contents(&live, b'b');

    let mut disk = baseline(false);
    let mut live = namespace();
    for index in live.count()..kernel::vfs::MAX_NODES {
        live.write(&std::format!("/TMP/F{index}"), b"keep").unwrap();
    }
    assert_eq!(
        recover(&mut fs, &mut live, Some(&snapshot), &mut disk),
        RecoveryOutcome::NamespaceFull
    );
    assert!(disk.operations.is_empty());
    assert!(live.find(PERSISTENT_PATH).is_none());
    live.remove("/TMP/F5").unwrap();
    live.remove("/TMP/F6").unwrap();
    assert_eq!(
        recover(&mut fs, &mut live, Some(&snapshot), &mut disk),
        RecoveryOutcome::Restored { generation: 3 }
    );
}

#[test]
fn recovery_rejects_every_scan_and_selected_reread_interruption_before_publication() {
    struct InterruptedRead {
        disk: Disk,
        reads: usize,
        fail_at: Option<usize>,
    }
    impl BlockIo for InterruptedRead {
        type Error = StorageError;

        fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), StorageError> {
            let at = self.reads;
            self.reads += 1;
            if self.fail_at == Some(at) {
                output[..117].fill(0xdd);
                return Err(StorageError::Device);
            }
            self.disk.read(lba, output)
        }
        fn write(&mut self, lba: u32, data: &[u8; SECTOR_BYTES]) -> Result<(), StorageError> {
            self.disk.write(lba, data)
        }
        fn flush(&mut self) -> Result<(), StorageError> {
            self.disk.flush()
        }
    }
    let baseline = baseline(false);
    let snapshot = upload(&mounted_fs());
    let mut probe = InterruptedRead {
        disk: baseline.clone(),
        reads: 0,
        fail_at: None,
    };
    let mut fs = mounted_fs();
    let mut live = contents(b'b');
    fs.recovery_write_with(
        &mut live,
        Some(&snapshot),
        &mut probe,
        &mut [0; SLOT_BYTES],
        &mut RamVfs::new(),
    );
    assert_eq!(probe.reads, 121);
    for repair in [false, true] {
        for fail_at in 0..probe.reads {
            let mut io = InterruptedRead {
                disk: baseline.clone(),
                reads: 0,
                fail_at: Some(fail_at),
            };
            let mut fs = mounted_fs();
            let mut live = contents(b'b');
            let mut scratch = [0x55; SLOT_BYTES];
            let mut candidate = contents(b'x');
            assert_eq!(
                fs.recovery_write_with(
                    &mut live,
                    (!repair).then_some(&snapshot),
                    &mut io,
                    &mut scratch,
                    &mut candidate
                ),
                RecoveryOutcome::IoFailure
            );
            assert!(fs.read_only());
            assert!(io.disk.operations.is_empty());
            assert_contents(&live, b'b');
            assert_eq!(candidate.count(), 0);
            assert!(scratch.iter().all(|byte| *byte == 0));
            io.fail_at = None;
            assert_eq!(
                fs.recovery_write_with(
                    &mut live,
                    Some(&snapshot),
                    &mut io,
                    &mut scratch,
                    &mut candidate
                ),
                RecoveryOutcome::Restored { generation: 3 }
            );
        }
    }
}

#[test]
fn failed_restore_does_not_relabel_unacknowledged_recovered_bytes_as_acknowledged() {
    use kernel::recovery_console::RecoveryConsole;
    let mut uncertain = baseline(false);
    let mut fs = mounted_fs();
    let mut live = contents(b'c');
    uncertain.failure = Some((43, Effect::After));
    assert_eq!(
        fs.sync_with(
            &mut live,
            |vfs| *vfs = contents(b'b'),
            &mut uncertain,
            &mut [0; SLOT_BYTES]
        ),
        CommitOutcome::Failed(CommitFailure::Unknown)
    );
    assert_contents(&live, b'b');
    assert!(core::str::from_utf8(live.read(STATUS_PATH).unwrap())
        .unwrap()
        .contains("view=last-acknowledged"));
    uncertain.power_cut();
    for (operation, effect, failure) in [
        (0, Effect::Before, CommitFailure::NotPublished),
        (43, Effect::After, CommitFailure::Unknown),
    ] {
        let mut disk = uncertain.clone();
        let mut fs = mounted_fs();
        let mut live = contents(b'b');
        live.write("/TMP/EXTRA", b"keep").unwrap();
        assert_eq!(
            fs.remount_read_only_with(
                &mut live,
                &mut disk,
                &mut [0; SLOT_BYTES],
                &mut RamVfs::new()
            ),
            ReadOnlyRemountOutcome::Mounted { generation: 3 }
        );
        assert_contents(&live, b'c'); // persisted, never acknowledged to its caller
        let mut snapshot = [0; SLOT_BYTES];
        assert!(fs.recovery_backup(&contents(b'd'), &mut snapshot));
        disk.operations.clear();
        disk.failure = Some((operation, effect));
        assert_eq!(
            recover(&mut fs, &mut live, Some(&snapshot), &mut disk),
            RecoveryOutcome::Failed(failure)
        );
        assert_contents(&live, b'c');
        assert_eq!(live.read("/TMP/EXTRA"), Ok(&b"keep"[..]));
        let status = core::str::from_utf8(live.read(STATUS_PATH).unwrap()).unwrap();
        assert!(status.contains("view=retained-ram"));
        assert!(!status.contains("last-acknowledged"));
        assert!(status.contains(if failure == CommitFailure::Unknown {
            "commit=unknown"
        } else {
            "commit=not-published"
        }));
        let mut console = RecoveryConsole::new();
        console.mounted_read_only();
        let mut lines = Vec::new();
        for byte in b"status\r" {
            console.feed(*byte, 1, &live, |line| {
                lines.push(std::string::String::from(line))
            });
        }
        assert!(lines
            .iter()
            .any(|line| line == "recovery view=media-snapshot access=readonly"));
        assert!(lines.iter().any(|line| line == "view=retained-ram"));
    }
}

#[test]
fn full_transfer_checks_pages_and_capacity_before_publication_and_retries_after_cut() {
    use kernel::vfs::{LARGE_FILE_BYTES, LARGE_USER_BYTES};
    let mut disk = large_disk();
    let (_, mut fs, mut live) = large_mount(&mut disk);
    let mut source = namespace();
    source.extend(test_arena());
    source.mkdir("/USER/Dir").unwrap();
    source.write("/USER/Dir/Empty", &[]).unwrap();
    let binary: Vec<_> = (0..LARGE_FILE_BYTES).map(|i| (i % 253) as u8).collect();
    source.write("/USER/Dir/A", &binary).unwrap();
    source
        .write("/USER/B", &vec![0xff; LARGE_FILE_BYTES])
        .unwrap();
    let mut bytes = vec![0; SLOT_BYTES + LARGE_USER_BYTES];
    assert_eq!(fs.backup_into(&source, &mut bytes), Some(bytes.len()));
    let mut scratch = [0; SLOT_BYTES];
    let mut candidate = RamVfs::new();
    candidate.extend(test_arena());
    disk.operations.clear();
    let mut attempt = |fs: &mut PersistentFs, live: &mut RamVfs, disk: &mut Disk, input: &[u8]| {
        let outcome = fs.recovery_write_with(live, Some(input), disk, &mut scratch, &mut candidate);
        assert!(fs.read_only());
        assert_eq!(candidate.count(), 0);
        assert_eq!(scratch, [0; SLOT_BYTES]);
        outcome
    };
    for index in [3072, SLOT_BYTES, SLOT_BYTES + DATA_PAGE, bytes.len() - 1] {
        bytes[index] ^= 1;
        assert_eq!(
            attempt(&mut fs, &mut live, &mut disk, &bytes),
            RecoveryOutcome::InvalidSnapshot
        );
        bytes[index] ^= 1;
    }
    assert_eq!(
        attempt(&mut fs, &mut live, &mut disk, &bytes[..bytes.len() - 1]),
        RecoveryOutcome::InvalidSnapshot
    );
    assert!(disk.operations.is_empty());
    let mut small = baseline(false);
    small.operations.clear();
    assert_eq!(
        attempt(&mut mounted_fs(), &mut contents(b'b'), &mut small, &bytes),
        RecoveryOutcome::NamespaceFull
    );
    assert!(small.operations.is_empty());
    disk.failure = Some((2048, Effect::Torn(123)));
    assert_eq!(
        attempt(&mut fs, &mut live, &mut disk, &bytes),
        RecoveryOutcome::Failed(CommitFailure::NotPublished)
    );
    assert_eq!(live.read(PERSISTENT_PATH).unwrap(), &[b'b'; 512]);
    disk.power_cut();
    assert_eq!(
        attempt(&mut fs, &mut live, &mut disk, &bytes),
        RecoveryOutcome::Restored { generation: 3 }
    );
    disk.power_cut();
    let (_, recovered, reopened) = large_mount(&mut disk);
    assert_eq!(recovered.generation, 3);
    for name in ["/USER/Dir/Empty", "/USER/Dir/A", "/USER/B"] {
        assert_eq!(reopened.read(name).unwrap(), source.read(name).unwrap());
    }
    assert_eq!(reopened.read(TEMP_PATH).unwrap(), TEMP_PAYLOAD);
    assert!(reopened.read(PERSISTENT_PATH).is_err());
}
