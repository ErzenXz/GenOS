//! Versioned, bounded schedules at the production BlockIo/commit/mount seam.
use super::*;
use std::{fmt::Write, string::String};

const GENERATOR: &str = "splitmix64-v1";
const MAX_CASES: u64 = 4096;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        value ^ (value >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
}

#[derive(Clone, Copy, Debug)]
struct Fault {
    at: usize,
    effect: Effect,
    flush_prefix: Option<usize>,
    reverse: bool,
    rotate: usize,
}

impl Fault {
    fn generate(random: &mut Random) -> Self {
        let mode = random.below(4);
        let mut at = random.below(44);
        let mut flush_prefix = None;
        let effect = match mode {
            0 => Effect::Before,
            1 => Effect::After,
            2 => {
                // Only actual writes may tear. Operations 1, 41 and 43 flush.
                let write = random.below(41);
                at = match write {
                    0 => 0,
                    40 => 42,
                    _ => write + 1,
                };
                Effect::Torn(1 + random.below(SECTOR_BYTES - 1))
            }
            _ => {
                let (operation, writes) = [(1, 1), (41, 39), (43, 1)][random.below(3)];
                at = operation;
                flush_prefix = Some(random.below(writes + 1));
                Effect::Before // Ignored when a partial flush is selected.
            }
        };
        Self {
            at,
            effect,
            flush_prefix,
            reverse: random.below(2) != 0,
            rotate: random.below(40),
        }
    }

    fn arm(self, disk: &mut Disk) {
        disk.operations.clear();
        disk.reverse = self.reverse;
        disk.rotate = self.rotate;
        if let Some(prefix) = self.flush_prefix {
            disk.flush_cut = Some((self.at, prefix));
        } else {
            disk.failure = Some((self.at, self.effect));
        }
    }
}

#[derive(Debug)]
struct Schedule {
    write_through: bool,
    faults: [Fault; 2],
    recovery_reads: [(usize, usize); 2],
}

impl Schedule {
    fn from_seed(seed: u64) -> Self {
        let mut random = Random(seed);
        Self {
            write_through: random.below(2) != 0,
            faults: [Fault::generate(&mut random), Fault::generate(&mut random)],
            recovery_reads: core::array::from_fn(|_| {
                (
                    random.below(SLOT_SECTORS as usize),
                    1 + random.below(SECTOR_BYTES - 1),
                )
            }),
        }
    }
}

struct TracedDisk<'a> {
    disk: &'a mut Disk,
    trace: &'a mut String,
    reads: usize,
    failed_read: Option<(usize, usize)>,
}

impl BlockIo for TracedDisk<'_> {
    type Error = StorageError;

    fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), StorageError> {
        let at = self.reads;
        self.reads += 1;
        let result = if let Some((_, prefix)) = self.failed_read.filter(|(index, _)| *index == at) {
            output[..prefix].fill(0xde);
            Err(StorageError::Device)
        } else {
            self.disk.read(lba, output)
        };
        writeln!(self.trace, "read {at} lba={lba} {result:?}").unwrap();
        result
    }

    fn write(&mut self, lba: u32, data: &[u8; SECTOR_BYTES]) -> Result<(), StorageError> {
        let at = self.disk.operations.len();
        let result = self.disk.write(lba, data);
        writeln!(self.trace, "write {at} lba={lba} {result:?}").unwrap();
        result
    }

    fn flush(&mut self) -> Result<(), StorageError> {
        let at = self.disk.operations.len();
        let result = self.disk.flush();
        writeln!(self.trace, "flush {at} {result:?}").unwrap();
        result
    }
}

fn artifact(name: &str, text: &str) {
    if let Some(directory) = std::env::var_os("GENOS_STORAGE_CORPUS") {
        std::fs::write(std::path::PathBuf::from(directory).join(name), text).unwrap();
    }
}

fn mount(disk: &mut TracedDisk<'_>) -> (PersistentBootState, PersistentFs, RamVfs) {
    let mut vfs = namespace();
    let (state, fs) = mount_device_with(&mut vfs, disk, &mut [0; SLOT_BYTES]);
    writeln!(disk.trace, "mount {state:?} generation={}", fs.generation).unwrap();
    (state, fs, vfs)
}

fn failed_commit(
    disk: &mut TracedDisk<'_>,
    fs: &mut PersistentFs,
    live: &mut RamVfs,
    fault: Fault,
    old: u8,
    new: u8,
) -> CommitFailure {
    fault.arm(disk.disk);
    let generation = fs.generation;
    let slot = fs.active_slot;
    let mut rollbacks = 0;
    let outcome = kernel::vfs_snapshot::VfsSnapshot::new().with_snapshot(live, |live, saved| {
        live.write(PERSISTENT_PATH, &[new; 512]).unwrap();
        fs.sync_with(
            live,
            |live| {
                rollbacks += 1;
                live.copy_from(saved);
            },
            disk,
            &mut [0; SLOT_BYTES],
        )
    });
    let expected = if fault.at >= 42 {
        CommitFailure::Unknown
    } else {
        CommitFailure::NotPublished
    };
    writeln!(disk.trace, "commit {outcome:?}").unwrap();
    assert_eq!(outcome, CommitOutcome::Failed(expected));
    assert_eq!(
        disk.disk.operations.len(),
        fault.at + 1,
        "fault must be reached"
    );
    assert_eq!(rollbacks, 1);
    assert_contents(live, old);
    assert!(fs.read_only());
    assert_eq!((fs.generation, fs.active_slot), (generation, slot));
    assert!(fs
        .cache
        .entries
        .iter()
        .all(|entry| !entry.valid && !entry.dirty));
    let trace_len = disk.trace.len();
    for _ in 0..3 {
        assert_eq!(
            fs.commit_with(live, disk, &mut [0; SLOT_BYTES]),
            CommitOutcome::Rejected
        );
    }
    assert_eq!(
        disk.trace.len(),
        trace_len,
        "quarantine must perform no I/O"
    );
    expected
}

fn recovered(
    disk: &mut TracedDisk<'_>,
    prior: u64,
    old: u8,
    new: u8,
    failure: CommitFailure,
) -> (PersistentFs, RamVfs, u8) {
    disk.disk.power_cut();
    writeln!(disk.trace, "power-cut").unwrap();
    let (state, fs, live) = mount(disk);
    assert!(matches!(
        state,
        PersistentBootState::Restored | PersistentBootState::Recovered
    ));
    assert!(
        fs.generation == prior || failure == CommitFailure::Unknown && fs.generation == prior + 1
    );
    let byte = if fs.generation == prior { old } else { new };
    assert_contents(&live, byte);
    (fs, live, byte)
}

fn run_case(seed: u64, schedule: &Schedule, trace: &mut String) {
    let mut disk = baseline(schedule.write_through);
    // Recovery begins with an invalid inactive generation, not a blank volume.
    disk.media[2][0] ^= 0x80;
    disk.power_cut();
    let mut io = TracedDisk {
        disk: &mut disk,
        trace,
        reads: 0,
        failed_read: None,
    };
    let (state, mut fs, mut live) = mount(&mut io);
    assert_eq!(state, PersistentBootState::Recovered);
    let failure = failed_commit(&mut io, &mut fs, &mut live, schedule.faults[0], b'b', b'n');
    let (mut fs, mut live, old) = recovered(&mut io, 2, b'b', b'n', failure);
    retain_case(
        &std::format!("schedule-{seed:016x}-first"),
        io.disk,
        &fs,
        &live,
    );

    // Establish the actual device-read count before addressing the selected
    // snapshot's second read. A transient failure here must not publish the
    // partially imported namespace or write/format the source volume.
    io.disk.operations.clear();
    io.reads = 0;
    let (_, control, _) = mount(&mut io);
    assert_eq!(control.generation, fs.generation);
    let reread_start = io.reads.checked_sub(SLOT_SECTORS as usize).unwrap();
    let media = io.disk.media.clone();
    for (offset, prefix) in schedule.recovery_reads {
        writeln!(
            io.trace,
            "recovery-attempt offset={offset} partial={prefix}"
        )
        .unwrap();
        io.disk.power_cut();
        io.reads = 0;
        io.failed_read = Some((reread_start + offset, prefix));
        let (state, mut failed, partial) = mount(&mut io);
        assert_eq!(state, PersistentBootState::Unavailable);
        assert!(
            io.reads > reread_start + offset,
            "read fault must be reached"
        );
        assert!(failed.read_only());
        assert_eq!(failed.active_slot, None);
        assert!(partial.find(PERSISTENT_PATH).is_none());
        assert!(partial.find(KEEP_PATH).is_none());
        assert_eq!(partial.read(TEMP_PATH), Ok(TEMP_PAYLOAD));
        let trace_len = io.trace.len();
        assert_eq!(
            failed.commit_with(&partial, &mut io, &mut [0; SLOT_BYTES]),
            CommitOutcome::Rejected
        );
        assert_eq!(io.trace.len(), trace_len);
        assert!(io.disk.operations.is_empty());
        assert_eq!(io.disk.media, media);
    }
    io.failed_read = None;
    io.disk.power_cut();
    // Start with a fresh cache after the bounded failed recovery attempts.
    (_, fs, live) = mount(&mut io);
    assert_contents(&live, old);
    let prior = fs.generation;
    let failure = failed_commit(&mut io, &mut fs, &mut live, schedule.faults[1], old, b'r');
    let (mut fs, mut live, _) = recovered(&mut io, prior, old, b'r', failure);
    retain_case(
        &std::format!("schedule-{seed:016x}-second"),
        io.disk,
        &fs,
        &live,
    );

    // Failure budgets are exhausted: a subsequent complete repair must work,
    // remain acknowledged after power loss, and leave no volatile writes.
    let generation = fs.generation;
    live.write(PERSISTENT_PATH, &[b'z'; 512]).unwrap();
    assert_eq!(
        fs.sync_with(
            &mut live,
            |_| panic!("successful repair rolled back"),
            &mut io,
            &mut [0; SLOT_BYTES]
        ),
        CommitOutcome::Committed
    );
    assert!(io.disk.queued.is_empty());
    assert!(fs.cache.entries.iter().all(|entry| !entry.dirty));
    io.disk.power_cut();
    let (_, fs, live) = mount(&mut io);
    assert_eq!(fs.generation, generation + 1);
    assert_contents(&live, b'z');
    assert!(io.disk.queued.is_empty());
    assert!(fs.cache.entries.iter().all(|entry| !entry.dirty));
    retain_case(
        &std::format!("schedule-{seed:016x}-success"),
        io.disk,
        &fs,
        &live,
    );
}

fn settings(seed: &str, cases: &str) -> Result<(u64, u64), &'static str> {
    let seed = seed.parse().map_err(|_| "seed must be decimal u64")?;
    let cases = cases.parse().map_err(|_| "cases must be decimal integer")?;
    if !(1..=MAX_CASES).contains(&cases) {
        return Err("cases must be in 1..=4096");
    }
    Ok((seed, cases))
}

#[test]
fn seeded_storage_recovery_schedules() {
    let (seed, cases) = settings(
        &std::env::var("GENOS_STORAGE_SCHEDULE_SEED").unwrap_or_else(|_| "0".into()),
        &std::env::var("GENOS_STORAGE_SCHEDULE_CASES").unwrap_or_else(|_| "64".into()),
    )
    .unwrap();
    for index in 0..cases {
        let seed = seed.wrapping_add(index);
        let schedule = Schedule::from_seed(seed);
        let mut trace = std::format!("generator={GENERATOR} seed={seed}\n");
        artifact(
            &std::format!("schedule-{seed:016x}.txt"),
            &std::format!("{trace}{schedule:#?}\n"),
        );
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_case(seed, &schedule, &mut trace)
        }));
        artifact(&std::format!("trace-{seed:016x}.txt"), &trace);
        if let Err(failure) = result {
            std::eprintln!("STORAGE_SCHEDULE_FAILED generator={GENERATOR} seed={seed} replay: python3 tools/test_storage_schedules.py --seed {seed} --cases 1");
            std::panic::resume_unwind(failure);
        }
    }
}

#[test]
fn schedule_bounds_and_generator_are_stable() {
    assert_eq!(settings("0", "1"), Ok((0, 1)));
    assert_eq!(
        settings("18446744073709551615", "4096"),
        Ok((u64::MAX, MAX_CASES))
    );
    for (seed, cases) in [
        ("-1", "1"),
        ("18446744073709551616", "1"),
        ("0", "0"),
        ("0", "4097"),
        ("0", "garbage"),
    ] {
        assert!(settings(seed, cases).is_err());
    }
    assert_eq!(Random(0).next(), 0xe220a8397b1dcdaf);
    assert_eq!(Random(u64::MAX).next(), 0xe4d971771b652c20);
    assert_eq!(std::format!("{:?}", Schedule::from_seed(0)), "Schedule { write_through: true, faults: [Fault { at: 23, effect: Before, flush_prefix: None, reverse: false, rotate: 27 }, Fault { at: 32, effect: Torn(436), flush_prefix: None, reverse: false, rotate: 1 }], recovery_reads: [(6, 191), (31, 108)] }");
}

#[test]
fn retained_boundary_seeds_replay_identical_operation_traces() {
    for seed in [0, u64::MAX] {
        let mut first = String::new();
        let mut second = String::new();
        run_case(seed, &Schedule::from_seed(seed), &mut first);
        run_case(seed, &Schedule::from_seed(seed), &mut second);
        assert_eq!(first, second, "seed={seed}");
        assert_eq!(first.matches("mount Unavailable").count(), 2);
        assert_eq!(first.matches("commit Failed").count(), 2);
    }
}
