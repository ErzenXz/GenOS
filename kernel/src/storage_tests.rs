//! Faults run through the production write-back cache, snapshot encoder,
//! commit state machine, rollback callback, and remount decoder.
use super::*;
use std::{vec, vec::Vec};

#[path = "storage_schedule_tests.rs"]
mod schedules;

#[path = "recovery_schedule_tests.rs"]
mod cross_subsystem_schedules;

#[path = "storage_recovery_tests.rs"]
mod recovery;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Write(u32),
    Flush,
}

#[derive(Clone, Copy, Debug)]
enum Effect {
    Before,
    After,
    Torn(usize),
    Lost,
}

#[derive(Clone)]
struct Disk {
    media: Vec<[u8; SECTOR_BYTES]>,
    pending: Vec<[u8; SECTOR_BYTES]>,
    operations: Vec<Operation>,
    failure: Option<(usize, Effect)>,
    write_through: bool,
    queued: Vec<(u32, [u8; SECTOR_BYTES])>,
    reverse: bool,
    rotate: usize,
    flush_cut: Option<(usize, usize)>,
    read_failure: Vec<u32>,
}

impl Disk {
    fn new(write_through: bool) -> Self {
        let mut disk = Self {
            media: vec![[0; SECTOR_BYTES]; 128],
            pending: vec![[0; SECTOR_BYTES]; 128],
            operations: Vec::new(),
            failure: None,
            write_through,
            queued: Vec::new(),
            reverse: false,
            rotate: 0,
            flush_cut: None,
            read_failure: Vec::new(),
        };
        disk.media[0][450] = PARTITION_TYPE_GENOS;
        disk.media[0][454..458].copy_from_slice(&1u32.to_le_bytes());
        disk.media[0][458..462].copy_from_slice(&81u32.to_le_bytes());
        disk.media[0][510..512].copy_from_slice(&[0x55, 0xaa]);
        disk.power_cut();
        disk
    }

    fn operation(&mut self, op: Operation) -> Option<Effect> {
        let index = self.operations.len();
        self.operations.push(op);
        self.failure
            .filter(|(at, _)| *at == index)
            .map(|(_, effect)| effect)
    }

    fn power_cut(&mut self) {
        self.pending.clone_from(&self.media);
        self.queued.clear();
        self.failure = None;
        self.flush_cut = None;
    }
}

impl BlockIo for Disk {
    type Error = StorageError;

    fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), StorageError> {
        if self.read_failure.contains(&lba) {
            output[..128].fill(0xde);
            return Err(StorageError::Device);
        }
        *output = self.pending[lba as usize];
        Ok(())
    }

    fn write(&mut self, lba: u32, data: &[u8; SECTOR_BYTES]) -> Result<(), StorageError> {
        let effect = self.operation(Operation::Write(lba));
        if matches!(effect, Some(Effect::Before)) {
            return Err(StorageError::Device);
        }
        if matches!(effect, Some(Effect::Lost)) {
            return Ok(());
        }
        let len = match effect {
            Some(Effect::Torn(len)) => len,
            _ => SECTOR_BYTES,
        };
        self.pending[lba as usize][..len].copy_from_slice(&data[..len]);
        self.queued.push((lba, self.pending[lba as usize]));
        if self.write_through {
            self.media[lba as usize][..len].copy_from_slice(&data[..len]);
        }
        if effect.is_some() {
            Err(StorageError::Device)
        } else {
            Ok(())
        }
    }

    fn flush(&mut self) -> Result<(), StorageError> {
        let effect = self.operation(Operation::Flush);
        if matches!(effect, Some(Effect::Before)) {
            return Err(StorageError::Device);
        }
        if matches!(effect, Some(Effect::Lost)) {
            self.queued.clear();
            return Ok(());
        }
        let mut writes = core::mem::take(&mut self.queued);
        if self.reverse {
            writes.reverse();
        }
        if !writes.is_empty() {
            let rotate = self.rotate % writes.len();
            writes.rotate_left(rotate);
        }
        let cut = self
            .flush_cut
            .filter(|(at, _)| *at == self.operations.len() - 1);
        for (lba, sector) in writes.iter().take(cut.map_or(writes.len(), |(_, n)| n)) {
            self.media[*lba as usize] = *sector;
        }
        if cut.is_some() {
            return Err(StorageError::Device);
        }
        if effect.is_some() {
            Err(StorageError::Device)
        } else {
            Ok(())
        }
    }
}

#[test]
fn growth_callbacks_share_the_production_device_fault_seam_without_touching_gfs2() {
    use kernel::storage_device::{BlockAdapter, CallbackError};

    // The candidate region is disposable space outside both legacy slots.
    // This tests the shared device boundary, not a littlefs mount or decoder.
    for write_through in [false, true] {
        for at in 0..11 {
            for effect in [Effect::Before, Effect::After] {
                let mut disk = baseline(write_through);
                let legacy = disk.media[..82].to_vec();
                disk.failure = Some((at, effect));
                let mut adapter = BlockAdapter::new(&mut disk, 88, 16, false).unwrap();
                {
                    let mut operation = adapter.operation(11).unwrap();
                    let result = (|| {
                        operation.erase(1)?;
                        operation.program(1, 512, &[7; 1024])?;
                        operation.sync()
                    })();
                    assert_eq!(result, Err(CallbackError::Device(StorageError::Device)));
                    assert_eq!(operation.counts().total(), at as u64 + 1);
                    assert_eq!(operation.sync(), Err(CallbackError::Quarantined));
                }
                assert!(adapter.quarantined());
                assert_eq!(disk.operations.len(), at + 1);
                assert_eq!(disk.media[..82], legacy);
                disk.power_cut();
                let (_, restored) = remount(&mut disk);
                assert_eq!(restored.read(PERSISTENT_PATH), Ok(&[b'b'; 512][..]));
                assert_eq!(restored.read(KEEP_PATH), Ok(KEEP_PAYLOAD));
            }
        }
    }
}

fn empty_fs() -> PersistentFs {
    PersistentFs {
        payloads: None,
        partition: Some(Partition {
            start_lba: 1,
            sectors: 81,
            read_only: false,
        }),
        cache: BlockCache::new(),
        active_slot: None,
        active_large: false,
        generation: 0,
        read_only: false,
        quarantine: None,
    }
}

fn namespace() -> RamVfs {
    let mut vfs = RamVfs::new();
    vfs.init_root();
    vfs.mkdir("/USER").unwrap();
    vfs.mkdir("/TMP").unwrap();
    vfs.write(TEMP_PATH, TEMP_PAYLOAD).unwrap();
    seed_status(&mut vfs, b"state=healthy");
    vfs
}

fn contents(byte: u8) -> RamVfs {
    let mut vfs = namespace();
    vfs.write(PERSISTENT_PATH, &[byte; 512]).unwrap();
    vfs.write(KEEP_PATH, KEEP_PAYLOAD).unwrap();
    vfs
}

fn baseline(write_through: bool) -> Disk {
    let mut disk = Disk::new(write_through);
    let mut fs = empty_fs();
    let mut buffer = [0; SLOT_BYTES];
    for byte in *b"ab" {
        assert_eq!(
            fs.commit_with(&contents(byte), &mut disk, &mut buffer),
            CommitOutcome::Committed
        );
    }
    disk.operations.clear();
    disk
}

fn mounted_fs() -> PersistentFs {
    let mut fs = empty_fs();
    fs.active_slot = Some(1);
    fs.generation = 2;
    fs
}

fn remount(disk: &mut Disk) -> (PersistentFs, RamVfs) {
    let mut fs = empty_fs();
    let mut buffer = [0; SLOT_BYTES];
    let mut slots = [SlotSummary {
        generation: None,
        blank: false,
        readable: true,
    }; 2];
    for (slot, summary) in slots.iter_mut().enumerate() {
        fs.read_slot_with(slot, &mut buffer, disk).unwrap();
        summary.generation = validate_snapshot(&buffer).ok();
    }
    let selected = newest_valid_slot(&slots).expect("prior generation survives");
    fs.read_slot_with(selected, &mut buffer, disk).unwrap();
    let mut vfs = namespace();
    apply_snapshot(&mut vfs, &buffer).unwrap();
    fs.active_slot = Some(selected);
    fs.generation = slots[selected].generation.unwrap();
    (fs, vfs)
}

fn production_mount(disk: &mut Disk) -> (PersistentBootState, PersistentFs, RamVfs) {
    let mut vfs = namespace();
    let (state, fs) = mount_device_with(&mut vfs, disk, &mut [0; SLOT_BYTES]);
    (state, fs, vfs)
}

fn readonly_remount(
    fs: &mut PersistentFs,
    vfs: &mut RamVfs,
    disk: &mut impl BlockIo<Error = StorageError>,
) -> ReadOnlyRemountOutcome {
    let mut candidate = contents(b'z');
    let outcome = fs.remount_read_only_with(vfs, disk, &mut [0; SLOT_BYTES], &mut candidate);
    assert_eq!(candidate.count(), 0, "partial recovery scratch is cleared");
    assert!(fs.read_only());
    assert!(fs
        .cache
        .entries
        .iter()
        .all(|entry| !entry.valid && !entry.dirty));
    outcome
}

#[test]
fn readonly_remount_selects_media_atomically_and_never_replays_quarantined_cache() {
    let mut disk = baseline(false);
    let source = disk.media.clone();
    let mut fs = mounted_fs();
    fs.quarantine = Some(CommitFailure::Unknown);
    fs.cache
        .write(120, &[0xff; SECTOR_BYTES], &mut disk)
        .unwrap();
    let mut vfs = contents(b'x');
    vfs.write("/USER/STALE", b"unacknowledged").unwrap();
    vfs.write("/TMP/LOCAL", b"preserve session data").unwrap();
    for _ in 0..4 {
        assert_eq!(
            readonly_remount(&mut fs, &mut vfs, &mut disk),
            ReadOnlyRemountOutcome::Mounted { generation: 2 }
        );
        assert_contents(&vfs, b'b');
        assert!(vfs.find("/USER/STALE").is_none());
        assert_eq!(vfs.read("/TMP/LOCAL"), Ok(&b"preserve session data"[..]));
        assert_eq!(
            vfs.read(STATUS_PATH),
            Ok(&b"state=readonly\nview=recovered-media"[..])
        );
        assert_eq!(fs.quarantine, None);
        assert_eq!(
            fs.commit_with(&vfs, &mut disk, &mut [0; SLOT_BYTES]),
            CommitOutcome::Rejected
        );
        assert!(
            disk.operations.is_empty(),
            "recovery performs no write or flush"
        );
        assert_eq!(disk.media, source);
    }
}

#[test]
fn readonly_remount_rejects_blank_corrupt_unavailable_and_each_failed_sector_without_mutation() {
    let healthy = baseline(false);
    let mut cases = vec![(Disk::new(false), ReadOnlyRemountOutcome::InvalidSnapshot)];
    let mut corrupt = healthy.clone();
    corrupt.media[2][0] ^= 1;
    corrupt.media[42][0] ^= 1;
    corrupt.power_cut();
    cases.push((corrupt, ReadOnlyRemountOutcome::InvalidSnapshot));
    let mut absent = healthy.clone();
    absent.media[0][450] = 0;
    absent.power_cut();
    cases.push((absent, ReadOnlyRemountOutcome::Unavailable));
    // MBR, every slot sector, and failures that partially overwrite read output.
    for lba in 0..=81 {
        if lba == 1 {
            continue;
        }
        let mut failed = healthy.clone();
        failed.read_failure.push(lba);
        cases.push((failed, ReadOnlyRemountOutcome::IoFailure));
    }
    for (mut disk, expected) in cases {
        let media = disk.media.clone();
        let mut fs = mounted_fs();
        fs.quarantine = Some(CommitFailure::Unknown);
        fs.cache
            .write(120, &[0xff; SECTOR_BYTES], &mut disk)
            .unwrap();
        let mut vfs = contents(b'x');
        for _ in 0..2 {
            assert_eq!(readonly_remount(&mut fs, &mut vfs, &mut disk), expected);
            assert_contents(&vfs, b'x');
            assert_eq!(vfs.read(STATUS_PATH), Ok(&b"state=healthy"[..]));
            assert_eq!(fs.quarantine, Some(CommitFailure::Unknown));
            assert!(disk.operations.is_empty());
            assert_eq!(disk.media, media);
        }
    }
}

#[test]
fn readonly_remount_keeps_old_namespace_on_capacity_exhaustion_then_can_retry() {
    let mut disk = baseline(false);
    let mut fs = mounted_fs();
    let mut vfs = namespace();
    while vfs.count() < kernel::vfs::MAX_NODES {
        vfs.write(&std::format!("/TMP/F{}", vfs.count()), b"keep")
            .unwrap();
    }
    assert_eq!(
        readonly_remount(&mut fs, &mut vfs, &mut disk),
        ReadOnlyRemountOutcome::NamespaceFull
    );
    assert_eq!(vfs.count(), kernel::vfs::MAX_NODES);
    assert!(vfs.find(PERSISTENT_PATH).is_none());
    let last = std::format!("/TMP/F{}", kernel::vfs::MAX_NODES - 1);
    vfs.remove(&last).unwrap();
    let next = std::format!("/TMP/F{}", kernel::vfs::MAX_NODES - 2);
    vfs.remove(&next).unwrap();
    assert_eq!(
        readonly_remount(&mut fs, &mut vfs, &mut disk),
        ReadOnlyRemountOutcome::Mounted { generation: 2 }
    );
    assert_contents(&vfs, b'b');
    assert!(disk.operations.is_empty());
}

#[test]
fn readonly_remount_recovers_older_valid_slot_and_admits_exhausted_generation_readonly() {
    let mut disk = baseline(false);
    // A corrupt newer generation cannot hide the complete older snapshot.
    disk.media[42][0] ^= 1;
    disk.power_cut();
    let mut fs = mounted_fs();
    let mut vfs = contents(b'x');
    assert_eq!(
        readonly_remount(&mut fs, &mut vfs, &mut disk),
        ReadOnlyRemountOutcome::Mounted { generation: 1 }
    );
    assert_contents(&vfs, b'a');
    // A maximum generation needs neither increment nor repair for inspection.
    let mut snapshot = [0; SLOT_BYTES];
    encode_snapshot(&contents(b'm'), u64::MAX, &mut snapshot).unwrap();
    snapshot[7] = RECORD_COMMITTED;
    snapshot[RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4].fill(0);
    let sum = checksum(&snapshot);
    snapshot[RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4]
        .copy_from_slice(&sum.to_le_bytes());
    for (sector, bytes) in snapshot.chunks_exact(SECTOR_BYTES).enumerate() {
        disk.media[42 + sector].copy_from_slice(bytes);
    }
    disk.power_cut();
    assert_eq!(
        readonly_remount(&mut fs, &mut vfs, &mut disk),
        ReadOnlyRemountOutcome::Mounted {
            generation: u64::MAX
        }
    );
    assert_contents(&vfs, b'm');
    assert_eq!(
        fs.commit_with(&vfs, &mut disk, &mut snapshot),
        CommitOutcome::Rejected
    );
    assert!(disk.operations.is_empty());
}

#[test]
fn readonly_remount_selected_reread_failure_keeps_prior_ram_and_retries_cleanly() {
    struct ReadFailure {
        disk: Disk,
        reads: usize,
        fail_at: usize,
    }
    impl BlockIo for ReadFailure {
        type Error = StorageError;

        fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), StorageError> {
            let count = self.reads;
            self.reads += 1;
            if count == self.fail_at {
                output[..128].fill(0xdd);
                Err(StorageError::Device)
            } else {
                self.disk.read(lba, output)
            }
        }
        fn write(&mut self, _: u32, _: &[u8; SECTOR_BYTES]) -> Result<(), StorageError> {
            panic!("read-only remount issued write")
        }
        fn flush(&mut self) -> Result<(), StorageError> {
            panic!("read-only remount issued flush")
        }
    }
    // One MBR read plus both forty-sector scans precedes selected reread.
    for fail_at in 81..121 {
        let mut io = ReadFailure {
            disk: baseline(false),
            reads: 0,
            fail_at,
        };
        let mut fs = mounted_fs();
        let mut vfs = contents(b'x');
        assert_eq!(
            readonly_remount(&mut fs, &mut vfs, &mut io),
            ReadOnlyRemountOutcome::IoFailure
        );
        assert_contents(&vfs, b'x');
        io.fail_at = usize::MAX;
        assert_eq!(
            readonly_remount(&mut fs, &mut vfs, &mut io),
            ReadOnlyRemountOutcome::Mounted { generation: 2 }
        );
        assert_contents(&vfs, b'b');
    }
}

fn retain_case(name: &str, disk: &Disk, fs: &PersistentFs, vfs: &RamVfs) {
    let Some(directory) = std::env::var_os("GENOS_STORAGE_CORPUS") else {
        return;
    };
    let directory = std::path::PathBuf::from(directory);
    let bytes: Vec<u8> = disk.media.iter().flatten().copied().collect();
    let mut expected = match fs.active_slot {
        Some(slot) => std::format!("slot={slot} generation={}\n", fs.generation),
        None => "unavailable\n".into(),
    };
    for node in vfs
        .list_root()
        .filter(|node| node.path().starts_with("/USER/"))
    {
        use std::fmt::Write;
        write!(
            &mut expected,
            "{} {} ",
            if node.kind() == NodeKind::Directory {
                "dir"
            } else {
                "file"
            },
            node.path()
        )
        .unwrap();
        for byte in node.data() {
            write!(&mut expected, "{byte:02x}").unwrap();
        }
        expected.push('\n');
    }
    std::fs::write(directory.join(std::format!("{name}.img")), bytes).unwrap();
    std::fs::write(directory.join(std::format!("{name}.expected")), expected).unwrap();
}

fn assert_contents(vfs: &RamVfs, byte: u8) {
    assert_eq!(vfs.read(PERSISTENT_PATH), Ok(&[byte; 512][..]));
    assert_eq!(vfs.read(KEEP_PATH), Ok(KEEP_PAYLOAD));
    assert_eq!(vfs.read(TEMP_PATH), Ok(TEMP_PAYLOAD));
}

#[test]
fn final_flush_failure_can_mean_old_or_new_media_but_never_acknowledges_success() {
    for effect in [Effect::Before, Effect::After] {
        let mut disk = baseline(false);
        let mut fs = mounted_fs();
        let mut live = contents(b'n');
        disk.failure = Some((43, effect));
        assert_eq!(
            fs.sync_with(
                &mut live,
                |vfs| *vfs = contents(b'b'),
                &mut disk,
                &mut [0; SLOT_BYTES]
            ),
            CommitOutcome::Failed(CommitFailure::Unknown)
        );
        assert_contents(&live, b'b');
        assert_eq!(
            live.read(STATUS_PATH),
            Ok(&b"state=readonly\ncommit=unknown\nview=last-acknowledged\nrecovery=remount"[..])
        );
        disk.power_cut();
        let (recovered, files) = remount(&mut disk);
        let (generation, byte) = match effect {
            Effect::Before => (2, b'b'),
            Effect::After => (3, b'n'),
            Effect::Torn(_) | Effect::Lost => unreachable!(),
        };
        assert_eq!(recovered.generation, generation);
        assert_contents(&files, byte);
    }
}

#[test]
fn failed_flush_after_damaged_slot_recovery_leaves_usable_readonly_console() {
    use kernel::recovery_console::{InputEcho, RecoveryConsole};
    use std::string::String;

    let snapshot = |vfs: &RamVfs| {
        vfs.list_root()
            .map(|node| (String::from(node.path()), node.kind(), node.data().to_vec()))
            .collect::<Vec<_>>()
    };
    for effect in [Effect::Before, Effect::After] {
        let mut disk = baseline(false);
        // Recover with a damaged inactive generation, then fail two commits.
        // A post-persistence error can leave both slots valid for the next mount.
        // Each attempt is a new mount; quarantine never retries in place.
        disk.media[2][0] ^= 0x80;
        disk.power_cut();
        for attempt in 0..2 {
            let (state, mut fs, mut live) = production_mount(&mut disk);
            assert_eq!(
                state,
                if attempt == 0 || matches!(effect, Effect::Before) {
                    PersistentBootState::Recovered
                } else {
                    PersistentBootState::Restored
                }
            );
            let mut acknowledged = RamVfs::new();
            acknowledged.copy_from(&live);
            let previous = live.read(PERSISTENT_PATH).unwrap().to_vec();
            let replacement = if attempt == 0 { b'n' } else { b'r' };
            assert_ne!(previous, [replacement; 512]);
            live.write(PERSISTENT_PATH, &[replacement; 512]).unwrap();
            disk.operations.clear();
            disk.failure = Some((43, effect));
            assert_eq!(
                fs.sync_with(
                    &mut live,
                    |vfs| vfs.copy_from(&acknowledged),
                    &mut disk,
                    &mut [0; SLOT_BYTES],
                ),
                CommitOutcome::Failed(CommitFailure::Unknown)
            );
            let before = snapshot(&live);
            let operations = disk.operations.clone();
            let mut console = RecoveryConsole::new();
            for _ in 0..32 {
                let mut lines = Vec::<String>::new();
                // Cancel an unfinished repair command, reject an oversized line,
                // then inspect/export using the same parser after both errors.
                let input = [
                    &b"repair\x03"[..],
                    &[b'x'; 81],
                    b"\rstatus\rcat /TMP/SESSION.TXT\rexport /USER/PERSIST.TXT\rrepair\rhelp\r",
                ]
                .concat();
                let mut last = InputEcho::None;
                for byte in input {
                    last = console.feed(byte, 1, &live, |line| lines.push(line.into()));
                }
                assert_eq!(last, InputEcho::Prompt);
                for required in [
                    "^C",
                    "recovery line rejected: limit=80",
                    "state=readonly",
                    "commit=unknown",
                    "view=last-acknowledged",
                    "recovery=remount",
                    "session-only RAM data",
                    "RECOVERY_EXPORT_BEGIN bytes=512",
                    "RECOVERY_EXPORT_END",
                    "recovery command rejected; type help",
                    "recovery: help status ls cat /PATH export /PATH",
                ] {
                    assert!(lines.iter().any(|line| line == required), "{required}");
                }
                let hex = lines
                    .iter()
                    .filter_map(|line| line.strip_prefix("hex="))
                    .collect::<String>();
                let expected = previous
                    .iter()
                    .map(|byte| std::format!("{byte:02x}"))
                    .collect::<String>();
                assert_eq!(hex, expected);
            }
            assert_eq!(snapshot(&live), before);
            assert_eq!(disk.operations, operations);
            assert_eq!(
                fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
                CommitOutcome::Rejected
            );
            assert_eq!(disk.operations, operations);
            disk.power_cut();
        }
        let (_, fs, live) = production_mount(&mut disk);
        assert!(!fs.read_only());
        assert_contents(
            &live,
            if matches!(effect, Effect::After) {
                b'r'
            } else {
                b'b'
            },
        );
    }
}

#[test]
fn every_write_and_flush_error_quarantines_without_replaying_dirty_data() {
    for write_through in [false, true] {
        let baseline = baseline(write_through);
        let mut successful = baseline.clone();
        assert_eq!(
            mounted_fs().commit_with(&contents(b'n'), &mut successful, &mut [0; SLOT_BYTES]),
            CommitOutcome::Committed
        );
        assert_eq!(successful.operations.len(), 44);
        assert_eq!(
            successful
                .operations
                .iter()
                .filter(|op| **op == Operation::Flush)
                .count(),
            3
        );
        for at in 0..successful.operations.len() {
            for effect in [Effect::Before, Effect::After] {
                let mut disk = baseline.clone();
                disk.failure = Some((at, effect));
                let mut fs = mounted_fs();
                let mut live = contents(b'b');
                let mut snapshot = kernel::vfs_snapshot::VfsSnapshot::new();
                let failure = if at >= 42 {
                    CommitFailure::Unknown
                } else {
                    CommitFailure::NotPublished
                };
                assert_eq!(
                    snapshot.with_snapshot(&mut live, |live, saved| {
                        live.write(PERSISTENT_PATH, &[b'n'; 512]).unwrap();
                        fs.sync_with(
                            live,
                            |vfs| vfs.copy_from(saved),
                            &mut disk,
                            &mut [0; SLOT_BYTES],
                        )
                    }),
                    CommitOutcome::Failed(failure),
                    "write_through={write_through} at={at} effect={effect:?}"
                );
                assert_contents(&live, b'b');
                assert_eq!(
                    live.read(STATUS_PATH),
                    Ok(match failure {
                        CommitFailure::Unknown => &b"state=readonly\ncommit=unknown\nview=last-acknowledged\nrecovery=remount"[..],
                        CommitFailure::NotPublished => &b"state=readonly\ncommit=not-published\nview=last-acknowledged\nrecovery=remount"[..],
                    })
                );
                assert!(fs.read_only());
                assert_eq!(fs.active_slot, Some(1));
                assert_eq!(fs.generation, 2);
                assert!(fs
                    .cache
                    .entries
                    .iter()
                    .all(|entry| !entry.valid && !entry.dirty));
                let calls = disk.operations.len();
                assert_eq!(
                    fs.commit_with(&contents(b'x'), &mut disk, &mut [0; SLOT_BYTES]),
                    CommitOutcome::Rejected
                );
                assert_eq!(disk.operations.len(), calls, "quarantine performs no I/O");
                disk.power_cut();
                let (recovered, files) = remount(&mut disk);
                let new_on_media = at == 43 && matches!(effect, Effect::After)
                    || write_through && (at == 43 || at == 42 && matches!(effect, Effect::After));
                assert_eq!(recovered.generation, if new_on_media { 3 } else { 2 });
                assert_contents(&files, if new_on_media { b'n' } else { b'b' });
                let (_, actual, live) = production_mount(&mut disk);
                assert_eq!(actual.generation, recovered.generation);
                assert_contents(&live, if new_on_media { b'n' } else { b'b' });
                retain_case(
                    &std::format!("error-{write_through}-{at}-{effect:?}"),
                    &disk,
                    &actual,
                    &live,
                );
            }
        }
    }
}

#[test]
fn torn_sector_and_second_failure_during_recovery_preserve_a_valid_generation() {
    let original = baseline(true);
    for at in [0, 2, 20, 40, 42] {
        for prefix in [1, 8, 24, 128, 511] {
            let mut disk = original.clone();
            // Simulate an already damaged inactive slot, then fail the next
            // attempt to replace it: recovery itself is allowed to fail.
            disk.media[2][0] ^= 0x80;
            disk.power_cut();
            let (mut fs, mut live) = remount(&mut disk);
            live.write(PERSISTENT_PATH, &[b'n'; 512]).unwrap();
            disk.failure = Some((at, Effect::Torn(prefix)));
            assert!(matches!(
                fs.sync_with(
                    &mut live,
                    |vfs| *vfs = contents(b'b'),
                    &mut disk,
                    &mut [0; SLOT_BYTES]
                ),
                CommitOutcome::Failed(_)
            ));
            assert!(fs.read_only());
            disk.power_cut();
            let (recovered, files) = remount(&mut disk);
            assert!(matches!(recovered.generation, 2 | 3));
            assert_contents(
                &files,
                if recovered.generation == 3 {
                    b'n'
                } else {
                    b'b'
                },
            );
        }
    }
}

#[test]
fn successful_flush_is_durable_and_rejections_issue_no_device_commands() {
    let mut disk = baseline(false);
    let mut fs = mounted_fs();
    let mut live = contents(b'n');
    assert_eq!(
        fs.sync_with(
            &mut live,
            |_| panic!("successful commit cannot roll back"),
            &mut disk,
            &mut [0; SLOT_BYTES]
        ),
        CommitOutcome::Committed
    );
    disk.power_cut();
    let (mut fs, files) = remount(&mut disk);
    assert_contents(&files, b'n');
    assert_eq!(fs.generation, 3);
    let calls = disk.operations.len();
    fs.generation = u64::MAX;
    assert_eq!(
        fs.commit_with(&contents(b'x'), &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Rejected
    );
    assert!(!fs.read_only(), "counter overflow is a pre-I/O rejection");
    fs.generation = 3;
    assert_eq!(
        fs.commit_with(&namespace(), &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Rejected
    );
    fs.read_only = true;
    assert_eq!(
        fs.commit_with(&contents(b'x'), &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Rejected
    );
    let mut unavailable = PersistentFs::unavailable();
    assert!(unavailable.read_only());
    assert_eq!(
        unavailable.commit_with(&contents(b'x'), &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Rejected
    );
    assert_eq!(disk.operations.len(), calls);
}

#[test]
fn failed_mount_does_not_publish_a_partial_snapshot() {
    let disk = baseline(false);
    let mut snapshot = [0; SLOT_BYTES];
    for (index, sector) in disk.media[42..82].iter().enumerate() {
        snapshot[index * SECTOR_BYTES..(index + 1) * SECTOR_BYTES].copy_from_slice(sector);
    }
    assert_eq!(validate_snapshot(&snapshot), Ok(2));
    let used = u32::from_le_bytes(snapshot[16..20].try_into().unwrap()) as usize;
    let (_, _, _, second_entry) = decode_entry(&snapshot, RECORD_HEADER_BYTES, used).unwrap();
    snapshot[second_entry + ENTRY_HEADER_BYTES] = 0xff;
    let sum = checksum(&snapshot);
    snapshot[RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4]
        .copy_from_slice(&sum.to_le_bytes());
    // Namespace semantics are admission requirements too: a malformed newer
    // slot must not hide an older usable slot during generation selection.
    assert_eq!(
        validate_snapshot(&snapshot),
        Err(StorageError::InvalidRecord)
    );
    let mut vfs = namespace();
    let count = vfs.count();
    assert_eq!(
        apply_snapshot(&mut vfs, &snapshot),
        Err(StorageError::InvalidRecord)
    );
    assert_eq!(vfs.count(), count);
    assert!(vfs.find(PERSISTENT_PATH).is_none());
    assert_eq!(vfs.read(TEMP_PATH), Ok(TEMP_PAYLOAD));
}

#[test]
fn full_namespace_mount_failure_keeps_existing_files_and_reserved_status() {
    let mut snapshot = [0; SLOT_BYTES];
    encode_snapshot(&contents(b'n'), 3, &mut snapshot).unwrap();
    snapshot[7] = RECORD_COMMITTED;
    let sum = checksum(&snapshot);
    snapshot[RECORD_CHECKSUM_OFFSET..RECORD_CHECKSUM_OFFSET + 4]
        .copy_from_slice(&sum.to_le_bytes());
    let mut vfs = namespace();
    while vfs.count() < kernel::vfs::MAX_NODES - 1 {
        let name = std::format!("/TMP/F{}", vfs.count());
        vfs.write(&name, b"keep").unwrap();
    }
    let count = vfs.count();
    assert_eq!(apply_snapshot(&mut vfs, &snapshot), Err(StorageError::Vfs));
    assert_eq!(vfs.count(), count);
    assert!(vfs.find(PERSISTENT_PATH).is_none());
    assert!(vfs.find(KEEP_PATH).is_none());
    assert_eq!(vfs.read(STATUS_PATH), Ok(&b"state=healthy"[..]));
    assert_eq!(vfs.read(TEMP_PATH), Ok(TEMP_PAYLOAD));
}

#[test]
fn failed_partial_read_preserves_old_cache_identity_and_bytes() {
    let mut disk = Disk::new(false);
    let mut cache = BlockCache::new();
    let mut sector = [0; SECTOR_BYTES];
    for lba in 0..CACHE_ENTRIES as u32 {
        cache.read(lba, &mut sector, &mut disk).unwrap();
    }
    disk.read_failure.push(8);
    assert_eq!(
        cache.read(8, &mut sector, &mut disk),
        Err(StorageError::Device)
    );
    cache.read(0, &mut sector, &mut disk).unwrap();
    assert_eq!(
        sector, disk.media[0],
        "failed replacement cannot corrupt a cache hit"
    );
}

#[test]
fn reordered_writes_and_every_partial_flush_cut_recover_a_complete_generation() {
    // The device may reorder different sectors within one flush interval.
    // Every successful barrier still persists all accepted writes before it.
    for (reverse, rotate) in [(false, 0), (true, 0), (false, 17), (true, 11)] {
        for (operation, writes) in [(1, 1), (41, 39), (43, 1)] {
            for prefix in 0..=writes {
                let mut disk = baseline(false);
                disk.reverse = reverse;
                disk.rotate = rotate;
                disk.flush_cut = Some((operation, prefix));
                let mut fs = mounted_fs();
                let mut vfs = contents(b'n');
                let outcome = fs.sync_with(
                    &mut vfs,
                    |vfs| *vfs = contents(b'b'),
                    &mut disk,
                    &mut [0; SLOT_BYTES],
                );
                assert_eq!(
                    outcome,
                    CommitOutcome::Failed(if operation == 43 {
                        CommitFailure::Unknown
                    } else {
                        CommitFailure::NotPublished
                    })
                );
                assert!(fs.read_only());
                assert_contents(&vfs, b'b');
                disk.power_cut();
                let (_, mounted, live) = production_mount(&mut disk);
                let new = operation == 43 && prefix == 1;
                assert_eq!(mounted.generation, if new { 3 } else { 2 });
                assert_contents(&live, if new { b'n' } else { b'b' });
                retain_case(
                    &std::format!("reorder-{reverse}-{rotate}-{operation}-{prefix}"),
                    &disk,
                    &mounted,
                    &live,
                );
            }
        }
        let mut disk = baseline(false);
        disk.reverse = reverse;
        disk.rotate = rotate;
        assert_eq!(
            mounted_fs().commit_with(&contents(b'n'), &mut disk, &mut [0; SLOT_BYTES]),
            CommitOutcome::Committed
        );
        disk.power_cut();
        let (_, mounted, live) = production_mount(&mut disk);
        assert_eq!(mounted.generation, 3);
        assert_contents(&live, b'n');
    }
}

#[test]
fn lying_device_loses_acknowledged_durability_but_never_mounts_a_mixed_snapshot() {
    // Deliberately violates BlockIo's successful-write/flush contract. This is
    // detection/containment evidence, not a durability promise for lying media.
    let mut lost_acknowledged_commit = false;
    for operation in 0..44 {
        let mut disk = baseline(false);
        disk.failure = Some((operation, Effect::Lost));
        assert_eq!(
            mounted_fs().commit_with(&contents(b'n'), &mut disk, &mut [0; SLOT_BYTES]),
            CommitOutcome::Committed
        );
        disk.power_cut();
        let (_, mounted, live) = production_mount(&mut disk);
        assert!(matches!(mounted.generation, 2 | 3));
        assert_contents(&live, if mounted.generation == 3 { b'n' } else { b'b' });
        lost_acknowledged_commit |= mounted.generation == 2;
        retain_case(&std::format!("lost-{operation}"), &disk, &mounted, &live);
    }
    assert!(
        lost_acknowledged_commit,
        "test must demonstrate the limit of dishonest successful flushes"
    );
}

#[test]
fn either_or_both_corrupt_generations_and_unreadable_media_are_never_formatted() {
    for mask in 1..=3 {
        for offset in [0, 7, 20, 64, 511, 512, SLOT_BYTES - 1] {
            let mut disk = baseline(false);
            for (slot, offset_lba) in SLOT_OFFSETS.iter().enumerate() {
                if mask & (1 << slot) != 0 {
                    let lba = 1 + *offset_lba as usize + offset / SECTOR_BYTES;
                    disk.media[lba][offset % SECTOR_BYTES] ^= 0x80;
                }
            }
            disk.power_cut();
            let before = disk.media.clone();
            let (state, fs, vfs) = production_mount(&mut disk);
            assert!(
                disk.operations.is_empty(),
                "mount never repairs or formats damaged media"
            );
            assert_eq!(disk.media, before);
            if mask == 3 {
                assert_eq!(state, PersistentBootState::Unavailable);
                assert!(fs.read_only());
                assert!(vfs.find(PERSISTENT_PATH).is_none());
                assert_eq!(vfs.read(TEMP_PATH), Ok(TEMP_PAYLOAD));
            } else {
                assert_eq!(state, PersistentBootState::Recovered);
                assert_contents(&vfs, if mask == 1 { b'b' } else { b'a' });
            }
            retain_case(&std::format!("corrupt-{mask}-{offset}"), &disk, &fs, &vfs);
        }
    }
    for blank in [false, true] {
        for failed in [vec![0], vec![2], vec![42], vec![2, 42]] {
            let mut disk = if blank {
                Disk::new(false)
            } else {
                baseline(false)
            };
            disk.read_failure = failed.clone();
            let before = disk.media.clone();
            let (state, fs, _) = production_mount(&mut disk);
            assert!(disk.operations.is_empty());
            assert_eq!(disk.media, before);
            if blank || failed.contains(&0) || failed.len() == 2 {
                assert_eq!(state, PersistentBootState::Unavailable);
                assert!(fs.read_only());
            } else {
                assert_eq!(state, PersistentBootState::Recovered);
            }
        }
    }
}

#[test]
fn every_repair_failure_can_be_followed_by_another_failure_without_losing_the_source() {
    for first in 0..44 {
        let mut disk = baseline(false);
        disk.media[2][0] ^= 0x80;
        disk.power_cut();
        let (_, mut fs, mut live) = production_mount(&mut disk);
        live.write(PERSISTENT_PATH, &[b'n'; 512]).unwrap();
        disk.failure = Some((first, Effect::Before));
        assert!(matches!(
            fs.sync_with(
                &mut live,
                |vfs| *vfs = contents(b'b'),
                &mut disk,
                &mut [0; SLOT_BYTES]
            ),
            CommitOutcome::Failed(_)
        ));
        disk.power_cut();
        let (_, fs, live) = production_mount(&mut disk);
        assert_eq!(fs.generation, 2);
        assert_contents(&live, b'b');
        for second in [1, 41, 42, 43] {
            let mut again = disk.clone();
            again.operations.clear();
            again.failure = Some((second, Effect::After));
            let (_, mut fs, mut live) = production_mount(&mut again);
            live.write(PERSISTENT_PATH, &[b'r'; 512]).unwrap();
            assert!(matches!(
                fs.sync_with(
                    &mut live,
                    |vfs| *vfs = contents(b'b'),
                    &mut again,
                    &mut [0; SLOT_BYTES]
                ),
                CommitOutcome::Failed(_)
            ));
            assert_contents(&live, b'b');
            again.power_cut();
            let (_, fs, live) = production_mount(&mut again);
            assert_eq!(fs.generation, if second == 43 { 3 } else { 2 });
            assert_contents(&live, if second == 43 { b'r' } else { b'b' });
            retain_case(
                &std::format!("repeat-repair-{first}-{second}"),
                &again,
                &fs,
                &live,
            );
        }
    }
}

#[test]
fn full_volume_and_saturated_counters_keep_the_last_complete_snapshot() {
    let mut vfs = namespace();
    while vfs.count() < kernel::vfs::MAX_NODES {
        let name = std::format!("/USER/F{:02}{}", vfs.count(), "X".repeat(55));
        assert_eq!(name.len(), 64);
        vfs.write(&name, &[b'x'; 512]).unwrap();
    }
    let mut disk = Disk::new(false);
    let mut fs = empty_fs();
    assert_eq!(
        fs.commit_with(&vfs, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Committed
    );
    let before = disk.media.clone();
    assert!(vfs.write("/USER/EXTRA", b"no").is_err());
    assert_eq!(disk.media, before);
    fs.generation = u64::MAX;
    let operations = disk.operations.len();
    assert_eq!(
        fs.commit_with(&vfs, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Rejected
    );
    assert_eq!(disk.operations.len(), operations);
    assert_eq!(disk.media, before);
    fs.cache.clock = u64::MAX;
    fs.cache.hits = u64::MAX;
    fs.cache.misses = u64::MAX;
    fs.cache.writebacks = u64::MAX;
    fs.generation = 1;
    assert_eq!(
        fs.commit_with(&vfs, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Committed
    );
    disk.power_cut();
    let (_, fs, mounted) = production_mount(&mut disk);
    assert_eq!(fs.generation, 2);
    assert_eq!(mounted.count(), vfs.count());
    for node in vfs
        .list_root()
        .filter(|node| node.path().starts_with("/USER/"))
    {
        assert_eq!(mounted.read(node.path()), Ok(node.data()));
    }
    retain_case("full", &disk, &fs, &mounted);
}

#[test]
fn ata_flush_settles_then_waits_for_real_completion_and_rejects_error_or_timeout() {
    struct Control {
        statuses: std::collections::VecDeque<u8>,
        events: Vec<&'static str>,
        submitted: bool,
        settled: bool,
    }
    impl AtaControl for Control {
        fn status(&mut self) -> u8 {
            self.events.push("status");
            assert!(
                !self.submitted || self.settled,
                "stale pre-command idle is not completion"
            );
            self.statuses
                .pop_front()
                .expect("poll budget must remain bounded")
        }
        fn error(&mut self) -> u8 {
            self.events.push("error");
            4
        }
        fn command(&mut self, command: u8) {
            assert_eq!(command, 0xe7);
            self.events.push("flush");
            self.submitted = true;
        }
        fn settle(&mut self) {
            self.events.push("settle");
            self.settled = true;
        }
    }
    // A slow completion may consume the final sample, but never a second command.
    let mut delayed = Control {
        statuses: std::iter::repeat_n(0x80, 1024).chain([0x50]).collect(),
        events: Vec::new(),
        submitted: true,
        settled: true,
    };
    let mut ticks = [u64::MAX - 1, 0, 4_000_000].into_iter();
    assert_eq!(
        wait_status_with(false, &mut delayed, 1025, || ticks.next().unwrap()),
        Ok(())
    );
    assert!(ticks.next().is_none());
    assert!(delayed.statuses.is_empty());
    assert!(delayed.events.iter().all(|event| *event == "status"));

    for (statuses, expected) in [
        (vec![0x50, 0x80, 0x89, 0x58, 0x50], Ok(())),
        (vec![0x50, 0x80, 0x51], Err(StorageError::Device)),
        (vec![0x50, 0x70], Err(StorageError::Device)),
        (
            vec![0x50, 0x80, 0x80, 0x80, 0x80],
            Err(StorageError::Device),
        ),
        (
            vec![0x50, 0x58, 0x58, 0x58, 0x58],
            Err(StorageError::Device),
        ),
        // The previous ERR latch permits a new command, but an ERR in that
        // command's completion still fails. DF never permits submission.
        (vec![0x51, 0x51], Err(StorageError::Device)),
        (vec![0x41, 0x80, 0x50], Ok(())),
        (vec![0x70], Err(StorageError::Device)),
        (vec![0xff], Err(StorageError::Device)),
        (vec![0], Err(StorageError::Device)),
    ] {
        let mut io = Control {
            statuses: statuses.into(),
            events: Vec::new(),
            submitted: false,
            settled: false,
        };
        assert_eq!(ata_flush_with(&mut io, 4), expected);
        if io.submitted {
            assert_eq!(&io.events[..3], &["status", "flush", "settle"]);
        } else {
            assert!(!io.events.contains(&"flush"));
        }
    }
}

#[test]
fn stalled_completion_clock_has_a_finite_work_bound() {
    let mut reads = 0;
    pace_completion(|| {
        reads += 1;
        10
    });
    assert_eq!(reads, 65_537);
}

#[test]
fn lower_case_persistent_paths_are_durable_and_keep_filename_spelling() {
    let mut disk = baseline(false);
    let mut vfs = contents(b'b');
    vfs.mkdir("/user/Mixed").unwrap();
    vfs.write("/uSeR/mixed/Notes.txt", b"do not lose").unwrap();
    assert_eq!(
        mounted_fs().commit_with(&vfs, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Committed
    );
    disk.power_cut();
    let (_, fs, live) = production_mount(&mut disk);
    assert_eq!(live.read("/USER/Mixed/Notes.txt"), Ok(&b"do not lose"[..]));
    assert!(live
        .list_root()
        .any(|node| node.path() == "/USER/mixed/Notes.txt"));
    retain_case("case-insensitive", &disk, &fs, &live);
}

fn raw_snapshot(entries: &[(&str, NodeKind, &[u8])], generation: u64) -> [u8; SLOT_BYTES] {
    let mut snapshot = [0; SLOT_BYTES];
    snapshot[..4].copy_from_slice(b"GFS2");
    snapshot[4..6].copy_from_slice(&3u16.to_le_bytes());
    snapshot[6] = entries.len() as u8;
    snapshot[7] = RECORD_COMMITTED;
    snapshot[8..16].copy_from_slice(&generation.to_le_bytes());
    let mut cursor = 64;
    for (path, kind, data) in entries {
        snapshot[cursor] = path.len() as u8;
        snapshot[cursor + 1] = if *kind == NodeKind::Directory { 2 } else { 1 };
        snapshot[cursor + 2..cursor + 4].copy_from_slice(&(data.len() as u16).to_le_bytes());
        cursor += 4;
        snapshot[cursor..cursor + path.len()].copy_from_slice(path.as_bytes());
        cursor += path.len();
        snapshot[cursor..cursor + data.len()].copy_from_slice(data);
        cursor += data.len();
    }
    snapshot[16..20].copy_from_slice(&(cursor as u32).to_le_bytes());
    let sum = checksum(&snapshot);
    snapshot[20..24].copy_from_slice(&sum.to_le_bytes());
    snapshot
}

#[test]
fn semantically_invalid_newer_slots_do_not_shadow_a_mountable_old_generation() {
    let oversized = [b'x'; crate::vfs::MAX_FILE_BYTES + 1];
    let long_path = std::format!("/USER/{}", "X".repeat(59));
    let cases = [
        vec![("/USER/..", NodeKind::File, &b"x"[..])],
        vec![("/USER//X", NodeKind::File, &b"x"[..])],
        vec![("/USER/X X", NodeKind::File, &b"x"[..])],
        vec![("/USER/é", NodeKind::File, &b"x"[..])],
        vec![("/USER/MISSING/X", NodeKind::File, &b"x"[..])],
        vec![("/USER/BIG", NodeKind::File, &oversized[..])],
        vec![
            ("/USER/A", NodeKind::File, &oversized[..8192]),
            ("/USER/B", NodeKind::File, &oversized[..8192]),
            ("/USER/C", NodeKind::File, &oversized[..1025]),
        ],
        vec![(long_path.as_str(), NodeKind::File, &b"x"[..])],
        vec![
            ("/USER/X", NodeKind::File, &b"a"[..]),
            ("/USER/x", NodeKind::File, &b"b"[..]),
        ],
        vec![
            ("/USER/D/X", NodeKind::File, &b"x"[..]),
            ("/USER/D", NodeKind::Directory, &b""[..]),
        ],
        vec![
            ("/USER/D", NodeKind::File, &b"x"[..]),
            ("/USER/D/X", NodeKind::File, &b"x"[..]),
        ],
    ];
    for (index, entries) in cases.iter().enumerate() {
        let snapshot = raw_snapshot(entries, 3);
        assert_eq!(
            validate_snapshot(&snapshot),
            Err(StorageError::InvalidRecord)
        );
        let mut disk = baseline(false);
        for (index, sector) in snapshot.chunks_exact(512).enumerate() {
            disk.media[2 + index].copy_from_slice(sector);
        }
        disk.power_cut();
        let (state, fs, live) = production_mount(&mut disk);
        assert_eq!(state, PersistentBootState::Recovered);
        assert_eq!(fs.generation, 2);
        assert_contents(&live, b'b');
        retain_case(&std::format!("semantic-{index}"), &disk, &fs, &live);
    }
    let mut disk = baseline(false);
    // Equal counters choose slot zero in both implementations, never iterator
    // order's last maximum. Different payloads make a tie-policy drift visible.
    disk.media[42][8..16].copy_from_slice(&1u64.to_le_bytes());
    let mut snapshot = [0; SLOT_BYTES];
    for (index, sector) in disk.media[42..82].iter().enumerate() {
        snapshot[index * 512..(index + 1) * 512].copy_from_slice(sector);
    }
    let sum = checksum(&snapshot);
    disk.media[42][20..24].copy_from_slice(&sum.to_le_bytes());
    disk.power_cut();
    let (_, fs, live) = production_mount(&mut disk);
    assert_eq!(fs.active_slot, Some(0));
    assert_contents(&live, b'a');
    retain_case("generation-tie", &disk, &fs, &live);
}

#[test]
fn every_failed_fresh_creation_removes_unacknowledged_seeds_and_prevents_retry() {
    for write_through in [false, true] {
        for operation in 0..44 {
            for effect in [Effect::Before, Effect::After] {
                let mut disk = Disk::new(write_through);
                disk.failure = Some((operation, effect));
                let (state, mut fs, live) = production_mount(&mut disk);
                assert_eq!(state, PersistentBootState::Unavailable);
                assert!(fs.read_only());
                assert!(live.find(PERSISTENT_PATH).is_none());
                assert!(live.find(KEEP_PATH).is_none());
                assert_eq!(live.read(TEMP_PATH), Ok(TEMP_PAYLOAD));
                let calls = disk.operations.len();
                assert_eq!(
                    fs.commit_with(&contents(b'x'), &mut disk, &mut [0; SLOT_BYTES]),
                    CommitOutcome::Rejected
                );
                assert_eq!(disk.operations.len(), calls);
                // A fresh mount may reveal a fully published seed generation,
                // but a failed creation never advertises those files in RAM.
                disk.power_cut();
                let mut snapshot = [0; SLOT_BYTES];
                for (index, sector) in disk.media[2..42].iter().enumerate() {
                    snapshot[index * 512..(index + 1) * 512].copy_from_slice(sector);
                }
                if validate_snapshot(&snapshot).is_ok() {
                    let mut recovered = namespace();
                    apply_snapshot(&mut recovered, &snapshot).unwrap();
                    assert_eq!(recovered.read(PERSISTENT_PATH), Ok(PERSISTENT_PAYLOAD));
                    assert_eq!(recovered.read(KEEP_PATH), Ok(KEEP_PAYLOAD));
                }
            }
        }
    }
}

#[test]
fn quota_short_write_acknowledgement_and_recovery_are_complete_snapshots() {
    use crate::vfs::{VfsError, MAX_FILE_BYTES};
    use crate::vfs_snapshot::VfsSnapshot;

    for write_through in [false, true] {
        let mut original = Disk::new(write_through);
        let mut fs = empty_fs();
        let mut original_view = contents(b'b');
        original_view
            .write(PERSISTENT_PATH, &[b'b'; MAX_FILE_BYTES])
            .unwrap();
        for _ in 0..2 {
            assert_eq!(
                fs.commit_with(&original_view, &mut original, &mut [0; SLOT_BYTES]),
                CommitOutcome::Committed
            );
        }
        original.operations.clear();
        let mut expected = [b'b'; MAX_FILE_BYTES];
        expected[MAX_FILE_BYTES - 2..].copy_from_slice(b"xy");
        // Success plus before/after failure at every device operation. The
        // returned prefix is acknowledged only after the final flush succeeds.
        for failure in core::iter::once(None)
            .chain((0..44).flat_map(|at| [Some((at, Effect::Before)), Some((at, Effect::After))]))
        {
            let mut disk = original.clone();
            disk.failure = failure;
            let mut fs = mounted_fs();
            let mut live = contents(b'b');
            live.copy_from(&original_view);
            let mut snapshot = VfsSnapshot::new();
            let acknowledged = snapshot.with_snapshot(&mut live, |live, saved| {
                let count = live
                    .write_at(PERSISTENT_PATH, MAX_FILE_BYTES - 2, b"xyz")
                    .unwrap();
                assert_eq!(count, 2);
                match fs.sync_with(
                    live,
                    |live| live.copy_from(saved),
                    &mut disk,
                    &mut [0; SLOT_BYTES],
                ) {
                    CommitOutcome::Committed => Some(count),
                    CommitOutcome::Failed(_) => None,
                    CommitOutcome::Rejected => panic!("valid bounded snapshot rejected"),
                }
            });
            if failure.is_none() {
                assert_eq!(acknowledged, Some(2));
                assert_eq!(live.read(PERSISTENT_PATH).unwrap(), expected);
                let operations = disk.operations.len();
                assert_eq!(
                    live.write_at(PERSISTENT_PATH, MAX_FILE_BYTES, b"z"),
                    Err(VfsError::NoSpace)
                );
                assert_eq!(disk.operations.len(), operations);
            } else {
                assert_eq!(acknowledged, None);
                assert_eq!(live.read(PERSISTENT_PATH).unwrap(), &[b'b'; MAX_FILE_BYTES]);
                assert!(fs.read_only());
            }
            disk.power_cut();
            let (_, recovered) = remount(&mut disk);
            let bytes = recovered.read(PERSISTENT_PATH).unwrap();
            if acknowledged.is_some() {
                assert_eq!(bytes, expected);
            } else {
                assert!(bytes == [b'b'; MAX_FILE_BYTES] || bytes == expected);
            }
            assert_eq!(recovered.read(KEEP_PATH), Ok(KEEP_PAYLOAD));
            assert_eq!(recovered.read(TEMP_PATH), Ok(TEMP_PAYLOAD));
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum FileToolMutation {
    CopyNew,
    CopyReplace,
    MoveNew,
    MoveReplace,
    Edit,
    CommandEdit,
}

impl FileToolMutation {
    fn apply(self, vfs: &mut RamVfs) {
        if matches!(self, Self::Edit) {
            let mut editor = crate::file_tools::TextEditor::open(vfs, PERSISTENT_PATH).unwrap();
            editor.replace_line(1, b"edited").unwrap();
            editor.append_line(b"second").unwrap();
            editor.finish().write_to(vfs, PERSISTENT_PATH).unwrap();
            return;
        }
        use crate::{
            console_text::FixedText, file_tool_command::Command, path_policy::DirectoryScope,
        };
        use genos_abi::{USER_FILE_TOOL_COPY, USER_FILE_TOOL_MOVE, USER_FILE_TOOL_REPLACE};
        let (operation, target, line) = match self {
            Self::CopyNew => (USER_FILE_TOOL_COPY, "/USER/TOOL.TXT", 0),
            Self::CopyReplace => (USER_FILE_TOOL_COPY, KEEP_PATH, 0),
            Self::MoveNew => (USER_FILE_TOOL_MOVE, "/USER/TOOL.TXT", 0),
            Self::MoveReplace => (USER_FILE_TOOL_MOVE, KEEP_PATH, 0),
            Self::CommandEdit => (USER_FILE_TOOL_REPLACE, "edited", 1),
            Self::Edit => unreachable!(),
        };
        let command = Command::from_bytes(
            operation,
            PERSISTENT_PATH.as_bytes(),
            target.as_bytes(),
            line,
        )
        .unwrap();
        command
            .apply(vfs, DirectoryScope::new(FixedText::from_str("/")).unwrap())
            .unwrap();
    }

    fn assert_view(self, vfs: &RamVfs, published: bool) {
        use crate::vfs::VfsError;
        let moved = published && matches!(self, Self::MoveNew | Self::MoveReplace);
        assert_eq!(
            vfs.read(PERSISTENT_PATH),
            if moved {
                Err(VfsError::NotFound)
            } else if published && matches!(self, Self::Edit) {
                Ok(&b"edited\nsecond\n"[..])
            } else if published && matches!(self, Self::CommandEdit) {
                Ok(&b"edited"[..])
            } else {
                Ok(&[b'b'; 512][..])
            }
        );
        assert_eq!(
            vfs.read(KEEP_PATH),
            Ok(
                if published && matches!(self, Self::MoveReplace | Self::CopyReplace) {
                    &[b'b'; 512][..]
                } else {
                    KEEP_PAYLOAD
                }
            )
        );
        assert_eq!(
            vfs.read("/USER/TOOL.TXT"),
            if published && matches!(self, Self::CopyNew | Self::MoveNew) {
                Ok(&[b'b'; 512][..])
            } else {
                Err(VfsError::NotFound)
            }
        );
        let node_delta = if published && matches!(self, Self::CopyNew) {
            1
        } else {
            0
        };
        let removed = if published && matches!(self, Self::MoveReplace) {
            1
        } else {
            0
        };
        assert_eq!(vfs.count(), contents(b'b').count() + node_delta - removed);
        assert_eq!(vfs.read(TEMP_PATH), Ok(TEMP_PAYLOAD));
    }
}

#[test]
fn file_tools_commit_faults_keep_complete_old_or_new_namespace_without_lost_move() {
    use crate::vfs_snapshot::VfsSnapshot;
    for mutation in [
        FileToolMutation::CopyNew,
        FileToolMutation::CopyReplace,
        FileToolMutation::MoveNew,
        FileToolMutation::MoveReplace,
        FileToolMutation::Edit,
        FileToolMutation::CommandEdit,
    ] {
        for write_through in [false, true] {
            let original = baseline(write_through);
            let mut successful = original.clone();
            let mut changed = contents(b'b');
            mutation.apply(&mut changed);
            assert_eq!(
                mounted_fs().commit_with(&changed, &mut successful, &mut [0; SLOT_BYTES]),
                CommitOutcome::Committed
            );
            assert_eq!(successful.operations.len(), 44);
            let failures =
                core::iter::once(None).chain(successful.operations.iter().enumerate().flat_map(
                    |(at, operation)| {
                        [Some((at, Effect::Before)), Some((at, Effect::After))]
                            .into_iter()
                            .chain(
                                matches!(operation, Operation::Write(_))
                                    .then_some(Some((at, Effect::Torn(128)))),
                            )
                    },
                ));
            for failure in failures {
                let mut disk = original.clone();
                disk.failure = failure;
                let mut fs = mounted_fs();
                let mut live = contents(b'b');
                let outcome = VfsSnapshot::new().with_snapshot(&mut live, |live, saved| {
                    mutation.apply(live);
                    fs.sync_with(
                        live,
                        |vfs| vfs.copy_from(saved),
                        &mut disk,
                        &mut [0; SLOT_BYTES],
                    )
                });
                let acknowledged = failure.is_none();
                mutation.assert_view(&live, acknowledged);
                if acknowledged {
                    assert_eq!(outcome, CommitOutcome::Committed);
                    assert_eq!(fs.generation, 3);
                } else {
                    let failure_kind = if failure.unwrap().0 >= 42 {
                        CommitFailure::Unknown
                    } else {
                        CommitFailure::NotPublished
                    };
                    assert_eq!(
                        outcome,
                        CommitOutcome::Failed(failure_kind),
                        "{mutation:?} {failure:?} write_through={write_through}"
                    );
                    assert!(fs.read_only());
                    assert_eq!(live.read(STATUS_PATH), Ok(match failure_kind {
                        CommitFailure::Unknown => &b"state=readonly\ncommit=unknown\nview=last-acknowledged\nrecovery=remount"[..],
                        CommitFailure::NotPublished => &b"state=readonly\ncommit=not-published\nview=last-acknowledged\nrecovery=remount"[..],
                    }));
                    assert!(fs
                        .cache
                        .entries
                        .iter()
                        .all(|entry| !entry.valid && !entry.dirty));
                    let calls = disk.operations.len();
                    assert_eq!(
                        fs.commit_with(&changed, &mut disk, &mut [0; SLOT_BYTES]),
                        CommitOutcome::Rejected
                    );
                    assert_eq!(disk.operations.len(), calls);
                }
                disk.power_cut();
                let (_, recovered_fs, recovered) = production_mount(&mut disk);
                let published = recovered_fs.generation == 3;
                assert!(published || recovered_fs.generation == 2);
                assert!(!acknowledged || published);
                if matches!(outcome, CommitOutcome::Failed(CommitFailure::NotPublished)) {
                    assert!(!published);
                }
                mutation.assert_view(&recovered, published);
                retain_case(
                    &std::format!("file-tool-{mutation:?}-{write_through}-{failure:?}"),
                    &disk,
                    &recovered_fs,
                    &recovered,
                );
            }
        }
    }
}

#[test]
fn power_drain_seals_mount_and_flushes_without_writing_or_changing_snapshot() {
    for readonly in [false, true] {
        let mut fs = mounted_fs();
        fs.read_only = readonly;
        let mut vfs = contents(b'b');
        let mut disk = baseline(false);
        for _ in 0..16 {
            assert_eq!(
                fs.drain_for_power_with(&mut vfs, &mut disk),
                PowerDrainOutcome::Drained
            );
            assert!(fs.read_only());
            assert!(fs.cache.entries.iter().all(|e| !e.valid && !e.dirty));
            assert_eq!(fs.generation, 2);
        }
        assert_eq!(disk.operations, vec![Operation::Flush; 16]);
        assert_eq!(
            fs.commit_with(&vfs, &mut disk, &mut [0; SLOT_BYTES]),
            CommitOutcome::Rejected
        );
        assert_eq!(disk.operations.len(), 16);
    }
}

#[test]
fn power_drain_failure_quarantines_and_repetition_never_replays() {
    for effect in [Effect::Before, Effect::After] {
        let mut fs = mounted_fs();
        let mut vfs = contents(b'b');
        let mut disk = baseline(false);
        disk.failure = Some((0, effect));
        assert_eq!(
            fs.drain_for_power_with(&mut vfs, &mut disk),
            PowerDrainOutcome::Failed
        );
        assert_eq!(fs.quarantine, Some(CommitFailure::Unknown));
        assert!(fs.read_only());
        let status = vfs.read("/STORAGE.STATUS").unwrap();
        assert!(status
            .windows(b"commit=unknown".len())
            .any(|w| w == b"commit=unknown"));
        for _ in 0..32 {
            assert_eq!(
                fs.drain_for_power_with(&mut vfs, &mut disk),
                PowerDrainOutcome::Quarantined
            );
            assert!(fs.cache.entries.iter().all(|e| !e.valid && !e.dirty));
        }
        assert_eq!(disk.operations, vec![Operation::Flush]);
    }
}

#[test]
fn power_drain_unavailable_quarantined_and_dirty_mounts_never_write() {
    for prior in [
        None,
        Some(CommitFailure::NotPublished),
        Some(CommitFailure::Unknown),
    ] {
        let mut fs = mounted_fs();
        fs.quarantine = prior;
        fs.cache.entries[0].valid = true;
        fs.cache.entries[0].dirty = true;
        let mut vfs = contents(b'b');
        let mut disk = baseline(false);
        assert_eq!(
            fs.drain_for_power_with(&mut vfs, &mut disk),
            if prior.is_some() {
                PowerDrainOutcome::Quarantined
            } else {
                PowerDrainOutcome::Failed
            }
        );
        assert!(fs.read_only());
        assert!(fs.cache.entries.iter().all(|e| !e.valid && !e.dirty));
        assert!(disk.operations.is_empty());
        if let Some(failure) = prior {
            assert_eq!(fs.quarantine, Some(failure));
        }
    }
    let mut fs = PersistentFs::unavailable();
    let mut disk = baseline(false);
    for _ in 0..32 {
        assert_eq!(
            fs.drain_for_power_with(&mut contents(b'b'), &mut disk),
            PowerDrainOutcome::Unavailable
        );
    }
    assert!(disk.operations.is_empty());
}

#[test]
fn ata_retry_admission_distinguishes_old_error_from_pending_or_failed_device() {
    for status in [0x41, 0x50, 0x51] {
        assert_eq!(ata_command_idle(status), Ok(true));
    }
    for status in [0x80, 0x81, 0xa1, 0x58, 0x59, 0x10, 0x01] {
        assert_eq!(ata_command_idle(status), Ok(false));
    }
    for status in [0, 0xff, 0x70, 0x71] {
        assert_eq!(ata_command_idle(status), Err(StorageError::Device));
    }
    // A fresh read/write or flush must still observe a failed completion as
    // failure; admission is not a successful I/O or durability acknowledgement.
    assert_eq!(ata_status_ready(0x41, false), Err(StorageError::Device));
    assert_eq!(ata_status_ready(0x59, true), Err(StorageError::Device));
}

fn large_disk() -> Disk {
    let mut disk = baseline(false);
    disk.media
        .resize(1 + LARGE_PARTITION_SECTORS as usize, [0; SECTOR_BYTES]);
    disk.media[0][458..462].copy_from_slice(&LARGE_PARTITION_SECTORS.to_le_bytes());
    disk.power_cut();
    disk
}

fn test_arena() -> &'static mut [u8; kernel::vfs::LARGE_ARENA_BYTES] {
    vec![0u8; kernel::vfs::LARGE_ARENA_BYTES]
        .leak()
        .try_into()
        .unwrap()
}

fn large_mount(disk: &mut Disk) -> (PersistentBootState, PersistentFs, RamVfs) {
    let mut vfs = namespace();
    let slots = vec![0u8; 2 * kernel::vfs::LARGE_USER_BYTES]
        .leak()
        .as_chunks_mut::<{ kernel::vfs::LARGE_USER_BYTES }>()
        .0
        .try_into()
        .unwrap();
    let (state, fs) = mount_with_backing(
        &mut vfs,
        disk,
        &mut [0; SLOT_BYTES],
        Some((test_arena(), slots)),
    );
    (state, fs, vfs)
}

#[test]
fn large_volume_migrates_reopens_and_reclaims_two_mib() {
    use kernel::vfs::{VfsError, LARGE_FILE_BYTES, LARGE_USER_BYTES};
    let mut disk = large_disk();
    let (state, mut fs, mut live) = large_mount(&mut disk);
    assert_eq!(state, PersistentBootState::Restored);
    assert_eq!(live.file_limit(), LARGE_FILE_BYTES);
    assert_eq!(live.read(PERSISTENT_PATH).unwrap(), &[b'b'; 512]);
    let binary: Vec<u8> = (0..LARGE_FILE_BYTES).map(|i| (i % 251) as u8).collect();
    live.remove(KEEP_PATH).unwrap();
    live.write(PERSISTENT_PATH, &binary[..LARGE_FILE_BYTES - 2])
        .unwrap();
    assert_eq!(
        live.write_at(
            PERSISTENT_PATH,
            LARGE_FILE_BYTES - 2,
            &[
                binary[LARGE_FILE_BYTES - 2],
                binary[LARGE_FILE_BYTES - 1],
                7
            ]
        ),
        Ok(2)
    );
    assert_eq!(live.append(PERSISTENT_PATH, b"!"), Err(VfsError::NoSpace));
    live.copy_file(PERSISTENT_PATH, KEEP_PATH).unwrap();
    assert_eq!(live.user_bytes(), LARGE_USER_BYTES);
    assert_eq!(live.write("/USER/EXTRA", b"x"), Err(VfsError::NoSpace));
    assert_eq!(
        fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Committed
    );
    disk.power_cut();
    let (_, mut fs, mut live) = large_mount(&mut disk);
    assert_eq!(fs.generation, 3);
    assert_eq!(live.read(PERSISTENT_PATH).unwrap(), binary);
    assert_eq!(live.read(KEEP_PATH).unwrap(), binary);
    assert_eq!(live.read(TEMP_PATH).unwrap(), TEMP_PAYLOAD);
    assert!(!fs.recovery_backup(&live, &mut [0; SLOT_BYTES]));
    for value in [1, 2] {
        disk.operations.clear();
        live.write_at(KEEP_PATH, 20, &[value]).unwrap();
        assert_eq!(
            fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
            CommitOutcome::Committed
        );
    }
    assert!(
        disk.operations.len() <= 52,
        "one changed page plus metadata"
    );
    disk.power_cut();
    let (_, mut fs, mut live) = large_mount(&mut disk);
    assert_eq!(live.read(KEEP_PATH).unwrap()[20], 2);
    live.truncate(KEEP_PATH).unwrap();
    live.write(PERSISTENT_PATH, b"small again").unwrap();
    assert_eq!(
        fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Committed
    );
    disk.power_cut();
    let (_, fs, live) = large_mount(&mut disk);
    assert_eq!(fs.generation, 6);
    assert_eq!(live.read(PERSISTENT_PATH).unwrap(), b"small again");
    assert_eq!(live.user_bytes(), 11);
}

#[test]
fn large_volume_faults_and_corruption_never_publish_a_mixed_generation() {
    let mut disk = large_disk();
    let (_, mut fs, mut live) = large_mount(&mut disk);
    live.write(PERSISTENT_PATH, &[5; 10001]).unwrap();
    assert_eq!(
        fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Committed
    );
    let mut candidate = RamVfs::new();
    candidate.extend(test_arena());
    for op in [2, 10, 21, 22, 60, 62, 63] {
        disk.operations.clear();
        disk.failure = Some((op, Effect::Before));
        live.write(PERSISTENT_PATH, &[6; 10001]).unwrap();
        assert!(matches!(
            fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
            CommitOutcome::Failed(_)
        ));
        disk.power_cut();
        assert_eq!(
            fs.remount_read_only_with(&mut live, &mut disk, &mut [0; SLOT_BYTES], &mut candidate),
            ReadOnlyRemountOutcome::Mounted { generation: 3 }
        );
        assert_eq!(live.read(PERSISTENT_PATH).unwrap(), &[5; 10001]);
        fs.read_only = false;
        fs.partition.as_mut().unwrap().read_only = false;
    }
    live.write(PERSISTENT_PATH, &[6; 10001]).unwrap();
    assert_eq!(
        fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Committed
    );
    disk.media[(1 + DATA_START + DATA_SECTORS) as usize][20] ^= 1;
    disk.power_cut();
    let (state, fs, live) = large_mount(&mut disk);
    assert_eq!(state, PersistentBootState::Recovered);
    assert_eq!(fs.generation, 3);
    assert_eq!(live.read(PERSISTENT_PATH).unwrap(), &[5; 10001]);
}

#[test]
fn version_transition_keeps_legacy_readers_current_or_without_a_valid_slot_at_every_cut() {
    let mut disk = large_disk();
    let original = disk.media.clone();
    let (_, mut fs, mut live) = large_mount(&mut disk);
    let mut scratch = [0; SLOT_BYTES];
    let mut candidate = RamVfs::new();
    candidate.extend(test_arena());
    let mut proposed = namespace();
    proposed.extend(test_arena());
    proposed.write(PERSISTENT_PATH, &[7; 8193]).unwrap();

    disk.operations.clear();
    assert_eq!(
        fs.commit_with(&proposed, &mut disk, &mut scratch),
        CommitOutcome::Committed
    );
    let operations = disk.operations.clone();
    assert_eq!(
        operations
            .iter()
            .filter(|op| **op == Operation::Flush)
            .count(),
        9
    );
    for (index, op) in operations.iter().enumerate() {
        disk.media.clone_from(&original);
        disk.power_cut();
        disk.operations.clear();
        disk.write_through = true;
        fs.cache.discard();
        for payload in fs.payloads.as_mut().unwrap() {
            payload.known = 0;
        }
        fs.active_slot = Some(1);
        fs.generation = 2;
        fs.active_large = false;
        fs.read_only = false;
        fs.partition.as_mut().unwrap().read_only = false;
        fs.quarantine = None;
        disk.failure = Some((
            index,
            match op {
                Operation::Write(_) => Effect::Torn(31),
                Operation::Flush => Effect::After,
            },
        ));
        assert!(
            matches!(
                fs.commit_with(&proposed, &mut disk, &mut scratch),
                CommitOutcome::Failed(_)
            ),
            "cut {index}"
        );
        assert!(fs.read_only());
        disk.power_cut();
        let outcome = fs.remount_read_only_with(&mut live, &mut disk, &mut scratch, &mut candidate);
        assert!(
            matches!(outcome, ReadOnlyRemountOutcome::Mounted { .. }),
            "cut {index}"
        );
        match fs.generation {
            2 => assert_eq!(live.read(PERSISTENT_PATH).unwrap(), &[b'b'; 512]),
            3 => assert_eq!(live.read(PERSISTENT_PATH).unwrap(), &[7; 8193]),
            other => panic!("unexpected generation {other}"),
        }
        let mut legacy = None;
        for slot in 0..2 {
            fs.read_slot_with(slot, &mut scratch, &mut disk).unwrap();
            if let Ok(generation) = validate_snapshot(&scratch) {
                legacy = legacy.max(Some(generation));
            }
        }
        assert!(
            legacy.is_none() || legacy == Some(fs.generation),
            "cut {index}"
        );
    }
}

#[test]
fn migration_readback_refuses_lost_payload_then_retry_and_shrink_remain_v4() {
    let mut disk = large_disk();
    let (_, mut fs, mut live) = large_mount(&mut disk);
    live.write(PERSISTENT_PATH, &[8; 9000]).unwrap();
    disk.operations.clear();
    disk.failure = Some((2, Effect::Lost));
    assert_eq!(
        fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Failed(CommitFailure::NotPublished)
    );
    disk.power_cut();
    let (_, mut fs, mut live) = large_mount(&mut disk);
    assert_eq!(fs.generation, 2);
    assert_eq!(live.read(PERSISTENT_PATH).unwrap(), &[b'b'; 512]);
    for contents in [&[8; 9000][..], b"tiny"] {
        live.write(PERSISTENT_PATH, contents).unwrap();
        assert_eq!(
            fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
            CommitOutcome::Committed
        );
    }
    disk.power_cut();
    disk.media[0][450] = PARTITION_TYPE_GENOS_READ_ONLY;
    disk.power_cut();
    disk.operations.clear();
    let (state, mut fs, live) = large_mount(&mut disk);
    assert_eq!(state, PersistentBootState::ReadOnly);
    assert_eq!(live.read(PERSISTENT_PATH).unwrap(), b"tiny");
    for slot in 0..2 {
        let mut record = [0; SLOT_BYTES];
        fs.read_slot_with(slot, &mut record, &mut disk).unwrap();
        assert!(large_record(&record) && validate_snapshot(&record).is_err());
    }
    assert_eq!(
        fs.commit_with(&live, &mut disk, &mut [0; SLOT_BYTES]),
        CommitOutcome::Rejected
    );
    assert!(disk.operations.is_empty());
}
