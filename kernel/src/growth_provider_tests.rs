use super::*;
use std::{cell::RefCell, rc::Rc, vec, vec::Vec};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Command {
    Read(u32),
    Write(u32),
    Flush,
}

struct Model {
    media: Vec<u8>,
    pending: Vec<u8>,
    calls: Vec<Command>,
    fail: Option<(usize, bool)>,
}

#[derive(Clone)]
struct Disk(Rc<RefCell<Model>>);

impl Disk {
    fn new(blocks: usize) -> Self {
        Self::from_media(vec![0xff; blocks * 4096])
    }

    fn from_media(media: Vec<u8>) -> Self {
        Self(Rc::new(RefCell::new(Model {
            pending: media.clone(),
            media,
            calls: Vec::new(),
            fail: None,
        })))
    }

    fn calls(&self) -> usize {
        self.0.borrow().calls.len()
    }
    fn media(&self) -> Vec<u8> {
        self.0.borrow().media.clone()
    }
    fn power_cut(&self) {
        let mut disk = self.0.borrow_mut();
        disk.pending = disk.media.clone();
        disk.fail = None;
    }
    fn fail_after(&self, offset: usize, after: bool) {
        let mut disk = self.0.borrow_mut();
        disk.fail = Some((disk.calls.len() + offset, after));
    }

    fn adapter(&self, read_only: bool) -> BlockAdapter<Self> {
        let sectors = (self.0.borrow().media.len() / 512) as u32;
        BlockAdapter::new(self.clone(), 0, sectors, read_only).unwrap()
    }
}

impl SectorIo for Disk {
    type Error = ();
    fn read(&mut self, lba: u32, output: &mut [u8; 512]) -> Result<(), ()> {
        let mut disk = self.0.borrow_mut();
        let index = disk.calls.len();
        disk.calls.push(Command::Read(lba));
        output[..128].fill(0xde);
        if disk.fail == Some((index, false)) {
            return Err(());
        }
        output.copy_from_slice(&disk.pending[lba as usize * 512..(lba as usize + 1) * 512]);
        if disk.fail == Some((index, true)) {
            Err(())
        } else {
            Ok(())
        }
    }
    fn write(&mut self, lba: u32, input: &[u8; 512]) -> Result<(), ()> {
        let mut disk = self.0.borrow_mut();
        let index = disk.calls.len();
        disk.calls.push(Command::Write(lba));
        if disk.fail == Some((index, false)) {
            return Err(());
        }
        disk.pending[lba as usize * 512..(lba as usize + 1) * 512].copy_from_slice(input);
        if disk.fail == Some((index, true)) {
            Err(())
        } else {
            Ok(())
        }
    }
    fn flush(&mut self) -> Result<(), ()> {
        let mut disk = self.0.borrow_mut();
        let index = disk.calls.len();
        disk.calls.push(Command::Flush);
        if disk.fail == Some((index, false)) {
            return Err(());
        }
        disk.media = disk.pending.clone();
        if disk.fail == Some((index, true)) {
            Err(())
        } else {
            Ok(())
        }
    }
}

const OWNER: ProcessKey = ProcessKey {
    slot: 1,
    incarnation: 11,
};
const FOREIGN: ProcessKey = ProcessKey {
    slot: 1,
    incarnation: 12,
};
fn path(text: &str) -> Path {
    Path::new(text).unwrap()
}

fn formatted_disk(blocks: usize) -> Disk {
    let disk = Disk::new(blocks);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    Provider::format(storage.as_mut(), &mut adapter).unwrap();
    disk
}

#[test]
fn pinned_state_and_path_bounds_are_checked_without_legacy_text_truncation() {
    assert!(
        core::mem::size_of::<Storage>() + core::mem::size_of::<Provider<'_, '_, Disk>>()
            < 64 * 1024
    );
    assert_eq!(core::mem::align_of::<Storage>(), 16);
    // SAFETY: these pure C layout queries accept no pointers or callbacks.
    let (c_bytes, c_alignment) = unsafe { (gfs_size(), gfs_alignment()) };
    assert!(c_bytes <= C_STATE_BYTES);
    assert!(c_alignment <= core::mem::align_of::<Storage>());
    std::println!("GROWTH_PROVIDER_LAYOUT c_bytes={c_bytes} c_alignment={c_alignment} storage_bytes={} provider_bytes={}", core::mem::size_of::<Storage>(), core::mem::size_of::<Provider<'_, '_, Disk>>());
    let at_limit = std::format!("/{}", "A".repeat(254));
    assert_eq!(path(&at_limit).as_str(), at_limit);
    for invalid in [
        "", "relative", "/a//b", "/a/", "/.", "/..", "/a/../b", "/a b", "/a\0b", "/ü",
    ] {
        assert_eq!(Path::new(invalid), Err(Error::InvalidPath), "{invalid:?}");
    }
    assert_eq!(Path::new(&(at_limit + "a")), Err(Error::InvalidPath));
    assert!(Path::new(&std::format!("/{}", vec!["a"; 32].join("/"))).is_ok());
    assert_eq!(
        Path::new(&std::format!("/{}", vec!["a"; 33].join("/"))),
        Err(Error::InvalidPath)
    );
    for blocks in [1, 16385] {
        let disk = Disk::new(blocks);
        let mut adapter = disk.adapter(false);
        let mut storage = core::pin::pin!(Storage::new());
        assert_eq!(
            Provider::mount(storage.as_mut(), &mut adapter).err(),
            Some(Error::InvalidArgument)
        );
        assert_eq!(disk.calls(), 0);
    }
}

#[test]
fn one_mib_binary_file_short_counts_exhaustion_truncate_and_remount() {
    // Real littlefs on the proposed 64 MiB geometry; no whole-file provider copy.
    let disk = formatted_disk(16384);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    let id;
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        id = fs
            .open(OWNER, path("/binary"), OpenMode::CreateNew)
            .unwrap();
        let bytes: [u8; 4096] = core::array::from_fn(|i| (i % 251) as u8);
        let mut offset = 0;
        while offset < MAX_FILE_BYTES - 1 {
            let count = fs
                .write_at(
                    OWNER,
                    id,
                    offset,
                    &bytes[..(MAX_FILE_BYTES - 1 - offset).min(4096)],
                )
                .unwrap();
            assert!(count > 0 && count <= MAX_IO_BYTES);
            offset += count;
        }
        assert_eq!(fs.write_at(OWNER, id, offset, b"XY"), Ok(1));
        assert_eq!(
            fs.write_at(OWNER, id, MAX_FILE_BYTES, b"z"),
            Err(Error::NoSpace)
        );
        let calls = disk.calls();
        assert_eq!(fs.write_at(OWNER, id, MAX_FILE_BYTES, b""), Ok(0));
        assert_eq!(fs.read_at(OWNER, id, 0, &mut []), Ok(0));
        assert_eq!(disk.calls(), calls);
        assert_eq!(
            fs.metadata(path("/binary")).unwrap().bytes,
            MAX_FILE_BYTES as u32
        );
        fs.close(OWNER, id).unwrap();
        assert_eq!(fs.close(OWNER, id), Err(Error::Authority));
    }
    disk.power_cut();
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        let reopened = fs
            .open(OWNER, path("/binary"), OpenMode::ReadWrite)
            .unwrap();
        assert_ne!(id, reopened);
        assert_eq!(fs.read_at(OWNER, id, 0, &mut [0; 1]), Err(Error::Authority));
        let mut output = [0; 4096];
        for offset in (0..MAX_FILE_BYTES).step_by(4096) {
            assert_eq!(fs.read_at(OWNER, reopened, offset, &mut output), Ok(4096));
            for (i, byte) in output.iter().enumerate() {
                let expected = if offset + i == MAX_FILE_BYTES - 1 {
                    b'X'
                } else {
                    (i % 251) as u8
                };
                assert_eq!(*byte, expected, "offset={offset} i={i}");
            }
        }
        assert_eq!(
            fs.read_at(OWNER, reopened, MAX_FILE_BYTES, &mut output),
            Ok(0)
        );
        assert_eq!(fs.write_at(OWNER, reopened, 0, b"new"), Ok(3));
        fs.close(OWNER, reopened).unwrap();
        let truncated = fs.open(OWNER, path("/binary"), OpenMode::Truncate).unwrap();
        assert_eq!(fs.read_at(OWNER, truncated, 0, &mut output), Ok(0));
        assert_eq!(
            fs.write_at(OWNER, truncated, 1, b"hole"),
            Err(Error::Provider(-22))
        );
        assert_eq!(fs.write_at(OWNER, truncated, 0, b"reused"), Ok(6));
        fs.close(OWNER, truncated).unwrap();
        fs.remove(path("/binary")).unwrap();
        assert_eq!(fs.metadata(path("/binary")), Err(Error::Provider(-2)));
    }
}

#[test]
fn host_namespace_1024_entries_and_exact_255_byte_path_traverse_and_reclaim() {
    let disk = formatted_disk(1024);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        for i in 0..1024 {
            let id = fs
                .open(OWNER, path(&std::format!("/e{i:04}")), OpenMode::CreateNew)
                .unwrap();
            fs.close(OWNER, id).unwrap();
        }
        for i in 0..1024 {
            let entry = fs.directory_entry(path("/"), i).unwrap().unwrap();
            let end = entry.name.iter().position(|b| *b == 0).unwrap();
            assert_eq!(&entry.name[..end], std::format!("e{i:04}").as_bytes());
        }
        assert_eq!(fs.directory_entry(path("/"), 1024), Ok(None));
        assert_eq!(
            fs.directory_entry(path("/"), u32::MAX),
            Err(Error::InvalidArgument)
        );
        fs.remove(path("/e0001")).unwrap();
        let replacement = fs
            .open(OWNER, path("/reused"), OpenMode::CreateNew)
            .unwrap();
        fs.close(OWNER, replacement).unwrap();
        assert_eq!(
            fs.usage(),
            Ok(Usage {
                entries: 1024,
                bytes: 0
            })
        );
        let calls = disk.calls();
        assert_eq!(fs.mkdir(path("/denied_directory")), Err(Error::NoSpace));
        assert_eq!(
            fs.open(OWNER, path("/denied_file"), OpenMode::CreateNew),
            Err(Error::NoSpace)
        );
        assert_eq!(disk.calls(), calls);
        assert!(!fs.quarantined());
        // Make room for a directory and its child without reducing the earlier
        // exact 1024-entry enumeration or silently exempting directory nodes.
        fs.remove(path("/e0002")).unwrap();
        fs.remove(path("/e0003")).unwrap();
        fs.mkdir(path("/nested")).unwrap();
        let long = std::format!("/nested/{}", "n".repeat(247));
        assert_eq!(long.len(), 255);
        let id = fs.open(OWNER, path(&long), OpenMode::CreateNew).unwrap();
        assert_eq!(fs.write_at(OWNER, id, 0, b"long path retained"), Ok(18));
        fs.close(OWNER, id).unwrap();
    }
    disk.power_cut();
    let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
    let long = std::format!("/nested/{}", "n".repeat(247));
    let id = fs.open(OWNER, path(&long), OpenMode::Read).unwrap();
    let mut bytes = [0; 32];
    assert_eq!(fs.read_at(OWNER, id, 0, &mut bytes), Ok(18));
    assert_eq!(&bytes[..18], b"long path retained");
    assert!(fs.directory_entry(path("/"), 1022).unwrap().is_some());
    assert_eq!(fs.directory_entry(path("/"), 1023), Ok(None));
    assert_eq!(
        fs.usage(),
        Ok(Usage {
            entries: 1024,
            bytes: 18
        })
    );
    assert_eq!(fs.metadata(path("/denied_file")), Err(Error::Provider(-2)));
    assert_eq!(
        fs.metadata(path("/denied_directory")),
        Err(Error::Provider(-2))
    );
}

#[test]
fn owner_and_pool_exhaustion_admit_before_create_and_cleanup_has_no_io() {
    let disk = formatted_disk(128);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
    let mut all = Vec::new();
    for owner in 1..=4 {
        let key = ProcessKey {
            slot: owner,
            incarnation: 99,
        };
        for index in 0..4 {
            let p = path(&std::format!("/f{owner}_{index}"));
            let id = fs.open(key, p, OpenMode::CreateNew).unwrap();
            all.push((key, p, id));
        }
        let calls = disk.calls();
        assert_eq!(
            fs.open(key, path("/denied_owner"), OpenMode::CreateNew),
            Err(Error::NoSpace)
        );
        assert_eq!(disk.calls(), calls);
    }
    let calls = disk.calls();
    assert_eq!(
        fs.open(OWNER, path("/denied_global"), OpenMode::CreateNew),
        Err(Error::NoSpace)
    );
    assert_eq!(disk.calls(), calls);
    assert_eq!(fs.open_count(), 16);
    assert_eq!(fs.close(FOREIGN, all[0].2), Err(Error::Authority));
    assert_eq!(
        fs.write_at(FOREIGN, all[0].2, 0, b"bad"),
        Err(Error::Authority)
    );
    assert_eq!(fs.remove(all[0].1), Err(Error::Busy));
    assert_eq!(disk.calls(), calls);
    let first = all[0].0;
    assert_eq!(
        fs.release_owner(ProcessKey {
            incarnation: 100,
            ..first
        }),
        0
    );
    assert_eq!(fs.release_owner(first), 4);
    assert_eq!(fs.release_owner(first), 0);
    assert_eq!(disk.calls(), calls);
    assert_eq!(
        fs.read_at(first, all[0].2, 0, &mut [0; 1]),
        Err(Error::Authority)
    );
    let replacement = fs.open(first, all[0].1, OpenMode::Read).unwrap();
    assert_ne!(replacement, all[0].2);
    assert_eq!(
        fs.write_at(first, replacement, 0, b"bad"),
        Err(Error::Authority)
    );
    fs.close(first, replacement).unwrap();
    assert_eq!(fs.metadata(path("/denied_owner")), Err(Error::Provider(-2)));
    assert_eq!(
        fs.metadata(path("/denied_global")),
        Err(Error::Provider(-2))
    );
    let calls = disk.calls();
    drop(fs);
    assert_eq!(disk.calls(), calls);
}

#[test]
fn readonly_and_unreadable_mounts_never_format_or_write() {
    let disk = formatted_disk(128);
    let mut storage = core::pin::pin!(Storage::new());
    let mut adapter = disk.adapter(true);
    let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
    let calls = disk.calls();
    assert_eq!(fs.mkdir(path("/denied")), Err(Error::ReadOnly));
    assert_eq!(
        fs.open(OWNER, path("/denied"), OpenMode::CreateNew),
        Err(Error::ReadOnly)
    );
    assert_eq!(disk.calls(), calls);
    drop(fs);
    assert_eq!(disk.calls(), calls);
    assert_eq!(
        Provider::format(storage.as_mut(), &mut adapter),
        Err(Error::ReadOnly)
    );
    let disk = Disk::new(128);
    let media = disk.media();
    let mut adapter = disk.adapter(false);
    assert!(Provider::mount(storage.as_mut(), &mut adapter).is_err());
    assert_eq!(disk.media(), media);
    assert!(disk
        .0
        .borrow()
        .calls
        .iter()
        .all(|c| matches!(c, Command::Read(_))));
}

#[test]
fn every_before_after_sector_error_quarantines_without_disposal_commit() {
    let disk = formatted_disk(128);
    let mut storage = core::pin::pin!(Storage::new());
    let mut adapter = disk.adapter(false);
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        for (p, bytes) in [("/target", &[0x11; 512][..]), ("/peer", &b"preserved"[..])] {
            let id = fs.open(OWNER, path(p), OpenMode::CreateNew).unwrap();
            fs.write_at(OWNER, id, 0, bytes).unwrap();
            fs.close(OWNER, id).unwrap();
        }
    }
    let baseline = disk.media();
    let commands;
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        let id = fs
            .open(OWNER, path("/target"), OpenMode::ReadWrite)
            .unwrap();
        let start = disk.calls();
        assert_eq!(fs.write_at(OWNER, id, 0, &[0x22; 512]), Ok(512));
        commands = disk.calls() - start;
        assert_eq!(commands as u64, fs.last_counts().total());
        assert!(commands > 0);
    }
    for at in 0..commands {
        for after in [false, true] {
            let disk = Disk::from_media(baseline.clone());
            let mut adapter = disk.adapter(false);
            {
                let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
                let id = fs
                    .open(OWNER, path("/target"), OpenMode::ReadWrite)
                    .unwrap();
                disk.fail_after(at, after);
                assert!(
                    fs.write_at(OWNER, id, 0, &[0x22; 512]).is_err(),
                    "{at}/{after}"
                );
                assert!(fs.quarantined(), "{at}/{after}");
                let calls = disk.calls();
                assert_eq!(fs.write_at(OWNER, id, 0, b"retry"), Err(Error::Quarantined));
                assert_eq!(
                    fs.read_at(OWNER, id, 0, &mut [0; 512]),
                    Err(Error::Quarantined)
                );
                assert_eq!(fs.release_owner(OWNER), 1);
                assert_eq!(fs.release_owner(OWNER), 0);
                drop(fs);
                assert_eq!(disk.calls(), calls, "disposal attempted I/O {at}/{after}");
            }
            disk.power_cut();
            let mut recovered = disk.adapter(true);
            let mut fs = Provider::mount(storage.as_mut(), &mut recovered).unwrap();
            let id = fs.open(OWNER, path("/target"), OpenMode::Read).unwrap();
            let mut output = [0; 512];
            assert_eq!(fs.read_at(OWNER, id, 0, &mut output), Ok(512));
            assert!(
                output == [0x11; 512] || output == [0x22; 512],
                "mixed {at}/{after}"
            );
            fs.close(OWNER, id).unwrap();
            let id = fs.open(OWNER, path("/peer"), OpenMode::Read).unwrap();
            assert_eq!(fs.read_at(OWNER, id, 0, &mut output), Ok(9));
            assert_eq!(&output[..9], b"preserved");
        }
    }
    std::println!(
        "GROWTH_PROVIDER_SECTOR_FAULTS operations={commands} cases={}",
        commands * 2
    );
}

#[test]
fn full_volume_failure_preserves_acknowledged_prefix_and_remove_reclaims_blocks() {
    let disk = formatted_disk(16);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    let mut acknowledged = 0;
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        let id = fs.open(OWNER, path("/full"), OpenMode::CreateNew).unwrap();
        loop {
            match fs.write_at(OWNER, id, acknowledged, &[0x67; 4096]) {
                Ok(count) => {
                    assert_eq!(count, 4096);
                    acknowledged += count;
                }
                Err(error) => {
                    assert_eq!(error, Error::Provider(-28));
                    assert!(fs.quarantined());
                    let calls = disk.calls();
                    assert_eq!(fs.write_at(OWNER, id, 0, b"retry"), Err(Error::Quarantined));
                    assert_eq!(disk.calls(), calls);
                    break;
                }
            }
            assert!(acknowledged < MAX_FILE_BYTES);
        }
    }
    assert!(acknowledged > 0);
    disk.power_cut();
    let mut adapter = disk.adapter(false);
    let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
    let id = fs.open(OWNER, path("/full"), OpenMode::Read).unwrap();
    let mut output = [0; 4096];
    for offset in (0..acknowledged).step_by(4096) {
        assert_eq!(fs.read_at(OWNER, id, offset, &mut output), Ok(4096));
        assert_eq!(output, [0x67; 4096]);
    }
    fs.close(OWNER, id).unwrap();
    fs.remove(path("/full")).unwrap();
    let id = fs
        .open(OWNER, path("/reused"), OpenMode::CreateNew)
        .unwrap();
    assert_eq!(fs.write_at(OWNER, id, 0, &[0x72; 4096]), Ok(4096));
}

#[test]
fn file_ids_never_authorize_another_mount_or_reinitialized_storage() {
    let disk = formatted_disk(128);
    let other_disk = formatted_disk(128);
    let mut adapter = disk.adapter(false);
    let mut other_adapter = other_disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    let mut other_storage = core::pin::pin!(Storage::new());
    let stale;
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        let mut other = Provider::mount(other_storage.as_mut(), &mut other_adapter).unwrap();
        stale = fs.open(OWNER, path("/one"), OpenMode::CreateNew).unwrap();
        let id = other
            .open(OWNER, path("/two"), OpenMode::CreateNew)
            .unwrap();
        assert_ne!(id, stale);
        let calls = other_disk.calls();
        assert_eq!(
            other.write_at(OWNER, stale, 0, b"foreign mount"),
            Err(Error::Authority)
        );
        assert_eq!(other.close(OWNER, stale), Err(Error::Authority));
        assert_eq!(other_disk.calls(), calls);
    }
    // Reinitialize the same pinned address without resetting the global sequence.
    let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
    let replacement = fs.open(OWNER, path("/one"), OpenMode::ReadWrite).unwrap();
    assert_ne!(replacement, stale);
    assert_eq!(fs.write_at(OWNER, stale, 0, b"old"), Err(Error::Authority));
    assert_eq!(fs.write_at(OWNER, replacement, 0, b"new"), Ok(3));
    for initial in [0, u64::MAX] {
        let sequence = AtomicU64::new(initial);
        assert_eq!(allocate_id(&sequence), Err(Error::NoSpace));
        assert_eq!(sequence.load(Ordering::Relaxed), initial);
    }
    let sequence = AtomicU64::new(u64::MAX - 1);
    assert_eq!(allocate_id(&sequence), Ok(u64::MAX - 1));
    assert_eq!(allocate_id(&sequence), Err(Error::NoSpace));
    assert_eq!(allocate_id(&sequence), Err(Error::NoSpace));
}

#[test]
fn unwinding_disposes_owned_slots_without_io_and_preserves_synced_files() {
    let disk = formatted_disk(128);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    let mut calls_before_panic = 0;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        let id = fs.open(OWNER, path("/kept"), OpenMode::CreateNew).unwrap();
        fs.write_at(OWNER, id, 0, b"synced").unwrap();
        calls_before_panic = disk.calls();
        panic!("lifecycle interruption between provider operations");
    }));
    assert!(result.is_err());
    assert_eq!(disk.calls(), calls_before_panic);
    let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
    assert_eq!(fs.metadata(path("/kept")).unwrap().bytes, 6);
}

#[test]
fn mounted_command_exhaustion_quarantines_and_cleanup_cannot_reset_budget() {
    let disk = formatted_disk(128);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
    // Exercise the real guard with a stricter cap, preserving the production
    // 131072 ceiling. Individual callbacks cannot start a fresh operation.
    fs.command_limit = 1;
    let before = disk.calls();
    assert!(fs.mkdir(path("/exhausted")).is_err());
    assert!(fs.quarantined());
    assert!(disk.calls() - before <= 1);
    assert!(fs.last_counts().total() <= 1);
    let calls = disk.calls();
    assert_eq!(fs.mkdir(path("/retry")), Err(Error::Quarantined));
    drop(fs);
    assert_eq!(disk.calls(), calls);
    disk.power_cut();
    let mut adapter = disk.adapter(true);
    let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
    assert_eq!(fs.metadata(path("/exhausted")), Err(Error::Provider(-2)));
}

#[test]
fn callback_admission_rejects_nulls_lengths_and_geometry_before_io() {
    let disk = Disk::new(16);
    let mut adapter = disk.adapter(false);
    let mut guard = adapter.operation(32).unwrap();
    let context = core::ptr::from_mut(&mut guard).cast::<c_void>();
    let mut bytes = [0xa5; 4096];
    // SAFETY: each nonnull context is this live, exclusively accessed guard;
    // every nonnull buffer covers 4096 initialized bytes. Oversized lengths
    // deliberately exercise rejection before either pointer is dereferenced.
    // Callbacks are sequential; no C or device retains these stack pointers.
    unsafe {
        let null = core::ptr::null_mut();
        assert_eq!(read::<Disk>(null, 0, 0, bytes.as_mut_ptr(), 512), -5);
        assert_eq!(program::<Disk>(null, 0, 0, bytes.as_ptr(), 512), -5);
        assert_eq!(erase::<Disk>(null, 0), -5);
        assert_eq!(sync::<Disk>(null), -5);
        assert_eq!(read::<Disk>(context, 0, 0, null.cast(), 512), -5);
        assert_eq!(program::<Disk>(context, 0, 0, null.cast(), 512), -5);
        for length in [0, 4097, u32::MAX] {
            assert_eq!(read::<Disk>(context, 0, 0, bytes.as_mut_ptr(), length), -5);
            assert_eq!(program::<Disk>(context, 0, 0, bytes.as_ptr(), length), -5);
        }
        for (block, offset, length) in [(16, 0, 512), (0, 1, 512), (0, 0, 1), (0, 4096, 512)] {
            assert_eq!(
                read::<Disk>(context, block, offset, bytes.as_mut_ptr(), length),
                -5
            );
            assert_eq!(
                program::<Disk>(context, block, offset, bytes.as_ptr(), length),
                -5
            );
        }
        assert_eq!(erase::<Disk>(context, 16), -5);
    }
    assert_eq!(bytes, [0xa5; 4096]);
    assert_eq!(guard.counts().total(), 0);
    drop(guard);
    assert_eq!(disk.calls(), 0);
    assert!(!adapter.quarantined());
    // Denied callbacks did not leave a dirty operation or consume later access.
    let mut guard = adapter.operation(1).unwrap();
    let context = core::ptr::from_mut(&mut guard).cast::<c_void>();
    // SAFETY: the same live-guard and full initialized-buffer bounds as above.
    assert_eq!(
        unsafe { read::<Disk>(context, 0, 0, bytes.as_mut_ptr(), 512) },
        0
    );
    assert_eq!(&bytes[..512], &[0xff; 512]);
    assert_eq!(&bytes[512..], &[0xa5; 3584]);
    assert_eq!(guard.counts().total(), 1);
    drop(guard);
    assert_eq!(disk.calls(), 1);
    assert!(!adapter.quarantined());
}

#[test]
fn aggregate_quota_short_io_overwrites_reclamation_and_owner_exit() {
    let disk = formatted_disk(128);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    let quotas = Quotas {
        entries: 3,
        bytes: 7,
    };
    {
        let mut fs = Provider::mount_with_quotas(storage.as_mut(), &mut adapter, quotas).unwrap();
        fs.mkdir(path("/dir")).unwrap();
        let a = fs.open(OWNER, path("/dir/a"), OpenMode::CreateNew).unwrap();
        let b = fs.open(FOREIGN, path("/b"), OpenMode::CreateNew).unwrap();
        assert_eq!(fs.write_at(OWNER, a, 0, b"abc"), Ok(3));
        assert_eq!(fs.write_at(FOREIGN, b, 0, b"12345"), Ok(4));
        assert_eq!(
            fs.usage(),
            Ok(Usage {
                entries: 3,
                bytes: 7
            })
        );
        let calls = disk.calls();
        assert_eq!(fs.write_at(OWNER, a, 3, b""), Ok(0));
        assert_eq!(fs.read_at(FOREIGN, b, 4, &mut []), Ok(0));
        assert_eq!(fs.mkdir(path("/denied")), Err(Error::NoSpace));
        assert_eq!(
            fs.open(OWNER, path("/denied"), OpenMode::CreateNew),
            Err(Error::NoSpace)
        );
        assert_eq!(disk.calls(), calls);
        assert_eq!(fs.write_at(OWNER, a, 3, b"x"), Err(Error::Provider(-28)));
        assert!(!fs.quarantined());
        // At full quota, an overwrite ending past EOF commits its fitting prefix.
        assert_eq!(fs.write_at(OWNER, a, 1, b"WXYZ"), Ok(2));
        let mut bytes = [0; 8];
        assert_eq!(fs.read_at(OWNER, a, 0, &mut bytes), Ok(3));
        assert_eq!(&bytes[..3], b"aWX");
        assert_eq!(
            fs.usage(),
            Ok(Usage {
                entries: 3,
                bytes: 7
            })
        );
        let calls = disk.calls();
        assert_eq!(fs.release_owner(FOREIGN), 1);
        assert_eq!(disk.calls(), calls);
        assert_eq!(fs.usage().unwrap().bytes, 7); // Persistent bytes survive exit.
        let b = fs.open(OWNER, path("/b"), OpenMode::Truncate).unwrap();
        assert_eq!(fs.usage().unwrap().bytes, 3);
        assert_eq!(fs.write_at(OWNER, a, 2, b"678901"), Ok(5));
        assert_eq!(fs.usage().unwrap().bytes, 7);
        fs.close(OWNER, a).unwrap();
        fs.close(OWNER, b).unwrap();
        fs.remove(path("/dir/a")).unwrap();
        assert_eq!(
            fs.usage(),
            Ok(Usage {
                entries: 2,
                bytes: 0
            })
        );
        fs.remove(path("/dir")).unwrap();
        fs.mkdir(path("/reclaimed")).unwrap();
    }
    disk.power_cut();
    let mut fs = Provider::mount_with_quotas(storage.as_mut(), &mut adapter, quotas).unwrap();
    assert_eq!(
        fs.usage(),
        Ok(Usage {
            entries: 2,
            bytes: 0
        })
    );
    let b = fs.open(FOREIGN, path("/b"), OpenMode::ReadWrite).unwrap();
    assert_eq!(fs.write_at(FOREIGN, b, 0, b"12345678"), Ok(7));
    assert_eq!(
        fs.usage(),
        Ok(Usage {
            entries: 2,
            bytes: 7
        })
    );
}

#[test]
fn quota_mount_recounts_or_refuses_without_mutating_media() {
    let disk = formatted_disk(128);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        fs.mkdir(path("/dir")).unwrap();
        let id = fs
            .open(OWNER, path("/dir/file"), OpenMode::CreateNew)
            .unwrap();
        fs.write_at(OWNER, id, 0, b"bytes").unwrap();
    }
    let media = disk.media();
    for read_only in [false, true] {
        for quotas in [
            Quotas {
                entries: 1,
                bytes: 5,
            },
            Quotas {
                entries: 2,
                bytes: 4,
            },
        ] {
            let mut adapter = disk.adapter(read_only);
            let calls = disk.calls();
            assert_eq!(
                Provider::mount_with_quotas(storage.as_mut(), &mut adapter, quotas).err(),
                Some(Error::Provider(-28))
            );
            assert!(disk.0.borrow().calls[calls..]
                .iter()
                .all(|c| matches!(c, Command::Read(_))));
            assert_eq!(disk.media(), media);
        }
    }
    for quotas in [
        Quotas {
            entries: 0,
            bytes: 0,
        },
        Quotas {
            entries: MAX_ENTRIES + 1,
            bytes: 0,
        },
        Quotas {
            entries: 1,
            bytes: MAX_TOTAL_BYTES + 1,
        },
    ] {
        let calls = disk.calls();
        assert_eq!(
            Provider::mount_with_quotas(storage.as_mut(), &mut adapter, quotas).err(),
            Some(Error::InvalidArgument)
        );
        assert_eq!(disk.calls(), calls);
    }
    let mut fs = Provider::mount_with_quotas(
        storage.as_mut(),
        &mut adapter,
        Quotas {
            entries: 2,
            bytes: 5,
        },
    )
    .unwrap();
    assert_eq!(
        fs.usage(),
        Ok(Usage {
            entries: 2,
            bytes: 5
        })
    );
    fs.remove(path("/dir/file")).unwrap();
    fs.remove(path("/dir")).unwrap();
    drop(fs);
    let mut fs = Provider::mount_with_quotas(
        storage.as_mut(),
        &mut adapter,
        Quotas {
            entries: 1,
            bytes: 0,
        },
    )
    .unwrap();
    let id = fs.open(OWNER, path("/empty"), OpenMode::CreateNew).unwrap();
    assert_eq!(fs.write_at(OWNER, id, 0, b"x"), Err(Error::Provider(-28)));
    assert_eq!(fs.write_at(OWNER, id, 0, b""), Ok(0));
    assert_eq!(
        fs.usage(),
        Ok(Usage {
            entries: 1,
            bytes: 0
        })
    );
    assert!(!fs.quarantined());
}

#[test]
fn quota_mutation_faults_recount_recovered_usage_and_dispose_without_io() {
    #[derive(Clone, Copy, Debug)]
    enum Mutation {
        Extend,
        Truncate,
        Remove,
        Create,
        Mkdir,
    }
    fn perform(fs: &mut Provider<'_, '_, Disk>, op: Mutation) -> Result<(), Error> {
        match op {
            Mutation::Extend => {
                let id = fs.open(OWNER, path("/target"), OpenMode::ReadWrite)?;
                assert_eq!(fs.write_at(OWNER, id, 5, b"extension")?, 5);
                fs.close(OWNER, id)
            }
            Mutation::Truncate => fs
                .open(OWNER, path("/target"), OpenMode::Truncate)
                .map(|_| ()),
            Mutation::Remove => fs.remove(path("/target")),
            Mutation::Create => fs
                .open(OWNER, path("/created"), OpenMode::CreateNew)
                .map(|_| ()),
            Mutation::Mkdir => fs.mkdir(path("/created")),
        }
    }
    let disk = formatted_disk(128);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    let quotas = Quotas {
        entries: 4,
        bytes: 13,
    };
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        fs.mkdir(path("/folder")).unwrap();
        for (name, data) in [("/target", &b"start"[..]), ("/peer", &b"old"[..])] {
            let id = fs.open(OWNER, path(name), OpenMode::CreateNew).unwrap();
            fs.write_at(OWNER, id, 0, data).unwrap();
            fs.close(OWNER, id).unwrap();
        }
    }
    let baseline = disk.media();
    let mut schedules = 0;
    for op in [
        Mutation::Extend,
        Mutation::Truncate,
        Mutation::Remove,
        Mutation::Create,
        Mutation::Mkdir,
    ] {
        let disk = Disk::from_media(baseline.clone());
        let mut adapter = disk.adapter(false);
        let (commands, completed);
        {
            let mut fs =
                Provider::mount_with_quotas(storage.as_mut(), &mut adapter, quotas).unwrap();
            let start = disk.calls();
            perform(&mut fs, op).unwrap();
            commands = disk.calls() - start;
            completed = fs.usage().unwrap();
        }
        for at in 0..commands {
            for after in [false, true] {
                let disk = Disk::from_media(baseline.clone());
                let mut adapter = disk.adapter(false);
                {
                    let mut fs =
                        Provider::mount_with_quotas(storage.as_mut(), &mut adapter, quotas)
                            .unwrap();
                    disk.fail_after(at, after);
                    assert!(perform(&mut fs, op).is_err(), "{op:?}/{at}/{after}");
                    assert_eq!(fs.usage(), Err(Error::Quarantined));
                    let calls = disk.calls();
                    fs.release_owner(OWNER);
                    drop(fs);
                    assert_eq!(disk.calls(), calls);
                }
                disk.power_cut();
                let mut adapter = disk.adapter(true);
                let mut fs =
                    Provider::mount_with_quotas(storage.as_mut(), &mut adapter, quotas).unwrap();
                let usage = fs.usage().unwrap();
                assert!(
                    usage
                        == Usage {
                            entries: 3,
                            bytes: 8
                        }
                        || usage == completed,
                    "{op:?}/{at}/{after}: {usage:?}"
                );
                // Reconcile the counter with independently queried namespace metadata.
                let mut observed = Usage {
                    entries: 2,
                    bytes: 3,
                }; // folder + unchanged peer
                match fs.metadata(path("/target")) {
                    Ok(meta) => {
                        observed.entries += 1;
                        observed.bytes += meta.bytes;
                        let id = fs.open(OWNER, path("/target"), OpenMode::Read).unwrap();
                        let mut data = [0; 16];
                        let count = fs.read_at(OWNER, id, 0, &mut data).unwrap();
                        assert!(
                            [&b"start"[..], &b"startexten"[..], &b""[..]].contains(&&data[..count])
                        );
                    }
                    Err(Error::Provider(-2)) => (),
                    other => panic!("unexpected metadata: {other:?}"),
                }
                if fs.metadata(path("/created")).is_ok() {
                    observed.entries += 1;
                }
                assert_eq!(usage, observed);
                let id = fs.open(FOREIGN, path("/peer"), OpenMode::Read).unwrap();
                let mut data = [0; 8];
                assert_eq!(fs.read_at(FOREIGN, id, 0, &mut data), Ok(3));
                assert_eq!(&data[..3], b"old");
                schedules += 1;
            }
        }
    }
    std::println!("GROWTH_QUOTA_MUTATION_FAULTS operations=5 schedules={schedules}");
}

#[test]
fn every_mount_recount_read_fault_preserves_media_and_releases_scan_state() {
    let disk = formatted_disk(128);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        fs.mkdir(path("/a")).unwrap();
        fs.mkdir(path("/a/b")).unwrap();
        fs.mkdir(path("/other")).unwrap();
        for (name, bytes) in [
            ("/a/b/file", &b"kept"[..]),
            ("/other/file", &b"sibling"[..]),
            ("/root", &b"xx"[..]),
        ] {
            let id = fs.open(OWNER, path(name), OpenMode::CreateNew).unwrap();
            fs.write_at(OWNER, id, 0, bytes).unwrap();
            fs.close(OWNER, id).unwrap();
        }
    }
    let baseline = disk.media();
    let start = disk.calls();
    drop(Provider::mount(storage.as_mut(), &mut adapter).unwrap());
    let commands = disk.calls() - start;
    for at in 0..commands {
        for after in [false, true] {
            let disk = Disk::from_media(baseline.clone());
            let mut adapter = disk.adapter(false);
            disk.fail_after(at, after);
            assert!(
                Provider::mount(storage.as_mut(), &mut adapter).is_err(),
                "{at}/{after}"
            );
            assert!(disk
                .0
                .borrow()
                .calls
                .iter()
                .all(|c| matches!(c, Command::Read(_))));
            assert_eq!(disk.media(), baseline);
            disk.power_cut();
            let mut adapter = disk.adapter(false);
            let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
            assert_eq!(
                fs.usage(),
                Ok(Usage {
                    entries: 6,
                    bytes: 13
                })
            );
            fs.remove(path("/a/b/file")).unwrap();
            fs.remove(path("/a/b")).unwrap();
            fs.remove(path("/a")).unwrap();
            fs.remove(path("/other/file")).unwrap();
            fs.remove(path("/other")).unwrap();
            fs.remove(path("/root")).unwrap();
            assert_eq!(fs.usage(), Ok(Usage::default()));
        }
    }
    std::println!(
        "GROWTH_QUOTA_RECOUNT_FAULTS commands={commands} schedules={}",
        commands * 2
    );
}

#[test]
fn recount_command_exhaustion_shares_mount_budget_and_cleans_up_without_io() {
    let disk = formatted_disk(128);
    let mut adapter = disk.adapter(false);
    let mut storage = core::pin::pin!(Storage::new());
    {
        let mut fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        fs.mkdir(path("/a")).unwrap();
        fs.mkdir(path("/a/b")).unwrap();
    }
    let media = disk.media();
    let start = disk.calls();
    drop(Provider::mount(storage.as_mut(), &mut adapter).unwrap());
    let commands = (disk.calls() - start) as u32;
    assert!(commands > 4);
    for limit in [1, 2, commands / 2, commands - 1] {
        let mut adapter = disk.adapter(false);
        let mut provider = Provider::prepare(storage.as_mut(), &mut adapter).unwrap();
        provider.command_limit = limit;
        let start = disk.calls();
        assert_eq!(
            Provider::mount_prepared(provider, Quotas::default()).err(),
            Some(Error::Provider(-5))
        );
        assert_eq!(disk.calls() - start, limit as usize);
        assert!(adapter.quarantined());
        assert!(disk.0.borrow().calls[start..]
            .iter()
            .all(|c| matches!(c, Command::Read(_))));
        assert_eq!(disk.media(), media);
        let mut adapter = disk.adapter(true);
        let fs = Provider::mount(storage.as_mut(), &mut adapter).unwrap();
        assert_eq!(
            fs.usage(),
            Ok(Usage {
                entries: 2,
                bytes: 0
            })
        );
    }
}
