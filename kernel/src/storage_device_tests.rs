use super::*;
use std::{vec, vec::Vec};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Command {
    Read(u32),
    Write(u32),
    Flush,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Fault;

struct Disk {
    base: u32,
    media: Vec<[u8; SECTOR_BYTES]>,
    pending: Vec<[u8; SECTOR_BYTES]>,
    calls: Vec<Command>,
    failure: Option<(usize, bool)>,
}

impl Disk {
    fn new(base: u32, sectors: usize) -> Self {
        Self {
            base,
            media: vec![[0x55; SECTOR_BYTES]; sectors],
            pending: vec![[0x55; SECTOR_BYTES]; sectors],
            calls: Vec::new(),
            failure: None,
        }
    }

    fn record(&mut self, command: Command) -> Option<bool> {
        let index = self.calls.len();
        self.calls.push(command);
        self.failure
            .filter(|(at, _)| *at == index)
            .map(|(_, after)| after)
    }
}

impl SectorIo for Disk {
    type Error = Fault;

    fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), Fault> {
        let failure = self.record(Command::Read(lba));
        // Even an error before successful completion may damage the buffer.
        output[..128].fill(0xde);
        if failure == Some(false) {
            return Err(Fault);
        }
        *output = self.pending[(lba - self.base) as usize];
        if failure == Some(true) {
            Err(Fault)
        } else {
            Ok(())
        }
    }

    fn write(&mut self, lba: u32, bytes: &[u8; SECTOR_BYTES]) -> Result<(), Fault> {
        let failure = self.record(Command::Write(lba));
        if failure == Some(false) {
            return Err(Fault);
        }
        self.pending[(lba - self.base) as usize] = *bytes;
        if failure == Some(true) {
            Err(Fault)
        } else {
            Ok(())
        }
    }

    fn flush(&mut self) -> Result<(), Fault> {
        let failure = self.record(Command::Flush);
        if failure == Some(false) {
            return Err(Fault);
        }
        self.media.clone_from(&self.pending);
        if failure == Some(true) {
            Err(Fault)
        } else {
            Ok(())
        }
    }
}

#[test]
fn callbacks_translate_exact_partition_sectors_and_sync_durable_bytes() {
    let mut disk = Disk::new(0, 32);
    let mut adapter = BlockAdapter::new(&mut disk, 8, 16, false).unwrap();
    assert_eq!(adapter.blocks(), 2);
    let bytes = core::array::from_fn::<_, 1024, _>(|i| (i % 251) as u8);
    {
        let mut op = adapter.operation(13).unwrap();
        op.erase(1).unwrap();
        op.program(1, 512, &bytes).unwrap();
        let mut output = [0; 1024];
        op.read(1, 512, &mut output).unwrap();
        assert_eq!(output, bytes);
        op.sync().unwrap();
        assert_eq!(
            op.counts(),
            CommandCounts {
                reads: 2,
                writes: 10,
                flushes: 1
            }
        );
    }
    assert!(!adapter.quarantined());
    drop(adapter);
    assert_eq!(&disk.media[17][..], &bytes[..512]);
    assert_eq!(&disk.media[18][..], &bytes[512..]);
    for sector in [16, 19, 20, 21, 22, 23] {
        assert_eq!(disk.media[sector], [0xff; SECTOR_BYTES]);
    }
    for sector in (0..16).chain(24..32) {
        assert_eq!(disk.media[sector], [0x55; SECTOR_BYTES]);
    }
    assert_eq!(disk.calls.last(), Some(&Command::Flush));
}

#[test]
fn invalid_geometry_alignment_lengths_and_overflow_issue_no_commands() {
    for (start, sectors) in [
        (0, 0),
        (0, 7),
        (0, 9),
        (u32::MAX - 6, 8),
        (16, u32::MAX - 7),
    ] {
        assert!(BlockAdapter::new(Disk::new(0, 0), start, sectors, false).is_none());
    }
    let mut disk = Disk::new(0, 24);
    let mut adapter = BlockAdapter::new(&mut disk, 8, 16, false).unwrap();
    assert!(matches!(
        adapter.operation(0),
        Err(CallbackError::InvalidRequest)
    ));
    assert!(matches!(
        adapter.operation(MAX_OPERATION_COMMANDS + 1),
        Err(CallbackError::InvalidRequest)
    ));
    {
        let mut op = adapter.operation(32).unwrap();
        for (block, offset, length) in [
            (2, 0, 512),
            (u32::MAX, 0, 512),
            (0, 1, 512),
            (0, 512, 511),
            (0, 0, 0),
            (0, 4096, 512),
            (0, 3584, 1024),
            (0, u32::MAX, 512),
        ] {
            let mut output = vec![0xa5; length];
            assert_eq!(
                op.read(block, offset, &mut output),
                Err(CallbackError::InvalidRequest)
            );
            assert!(output.iter().all(|byte| *byte == 0xa5));
            assert_eq!(
                op.program(block, offset, &output),
                Err(CallbackError::InvalidRequest)
            );
        }
        assert_eq!(op.erase(u32::MAX), Err(CallbackError::InvalidRequest));
        assert_eq!(op.counts().total(), 0);
    }
    assert!(!adapter.quarantined());
    drop(adapter);
    assert!(disk.calls.is_empty());
}

#[test]
fn last_representable_lba_is_allowed_without_wrapping() {
    let start = u32::MAX - 7;
    let mut disk = Disk::new(start, 8);
    let mut adapter = BlockAdapter::new(&mut disk, start, 8, false).unwrap();
    {
        let mut op = adapter.operation(10).unwrap();
        op.erase(0).unwrap();
        op.program(0, 3584, &[7; SECTOR_BYTES]).unwrap();
        op.sync().unwrap();
    }
    drop(adapter);
    assert_eq!(disk.calls[7], Command::Write(u32::MAX));
    assert_eq!(disk.calls[8], Command::Write(u32::MAX));
    assert_eq!(disk.media[7], [7; SECTOR_BYTES]);
}

#[test]
fn each_before_after_callback_command_failure_quarantines_without_cleanup_io() {
    // Eight erase writes, two program writes, two reads and the final flush.
    for at in 0..13 {
        for after in [false, true] {
            let mut disk = Disk::new(0, 16);
            disk.failure = Some((at, after));
            let mut adapter = BlockAdapter::new(&mut disk, 8, 8, false).unwrap();
            {
                let mut op = adapter.operation(13).unwrap();
                let result = (|| {
                    op.erase(0)?;
                    op.program(0, 512, &[7; 1024])?;
                    op.read(0, 512, &mut [0; 1024])?;
                    op.sync()
                })();
                assert_eq!(result, Err(CallbackError::Device(Fault)), "{at}/{after}");
                let before = op.counts();
                assert_eq!(before.total(), at as u64 + 1);
                assert_eq!(
                    op.read(0, 0, &mut [0; 512]),
                    Err(CallbackError::Quarantined)
                );
                assert_eq!(op.program(0, 0, &[0; 512]), Err(CallbackError::Quarantined));
                assert_eq!(op.erase(0), Err(CallbackError::Quarantined));
                assert_eq!(op.sync(), Err(CallbackError::Quarantined));
                assert_eq!(op.counts(), before);
            }
            assert!(adapter.quarantined());
            assert!(matches!(
                adapter.operation(13),
                Err(CallbackError::Quarantined)
            ));
            drop(adapter);
            assert_eq!(disk.calls.len(), at + 1, "drop must issue no I/O");
            if at == 12 && after {
                assert_eq!(disk.media[9], [7; 512], "failed flush can reach media");
            } else {
                assert!(disk.media.iter().all(|sector| *sector == [0x55; 512]));
            }
        }
    }
}

#[test]
fn failed_read_never_publishes_the_failing_sector() {
    for at in 0..2 {
        for after in [false, true] {
            let mut disk = Disk::new(0, 8);
            disk.failure = Some((at, after));
            let mut adapter = BlockAdapter::new(&mut disk, 0, 8, false).unwrap();
            let mut output = [0xa5; 1024];
            let mut op = adapter.operation(2).unwrap();
            assert_eq!(
                op.read(0, 0, &mut output),
                Err(CallbackError::Device(Fault))
            );
            assert!(output[..at * 512].iter().all(|byte| *byte == 0x55));
            assert!(output[at * 512..].iter().all(|byte| *byte == 0xa5));
        }
    }
}

#[test]
fn budget_exhaustion_admits_whole_callbacks_and_never_wraps_or_resets_quarantine() {
    for callback in 0..4 {
        let mut disk = Disk::new(0, 8);
        let mut adapter = BlockAdapter::new(&mut disk, 0, 8, false).unwrap();
        {
            let mut op = adapter.operation(1).unwrap();
            op.read(0, 0, &mut [0; 512]).unwrap();
            let result = match callback {
                0 => op.read(0, 0, &mut [0; 512]),
                1 => op.program(0, 0, &[0; 512]),
                2 => op.erase(0),
                _ => op.sync(),
            };
            assert_eq!(result, Err(CallbackError::BudgetExhausted));
            assert_eq!(op.counts().total(), 1);
        }
        assert!(matches!(
            adapter.operation(1),
            Err(CallbackError::Quarantined)
        ));
        drop(adapter);
        assert_eq!(disk.calls, [Command::Read(0)]);
    }
    let mut disk = Disk::new(0, 8);
    let mut adapter = BlockAdapter::new(&mut disk, 0, 8, false).unwrap();
    {
        let mut op = adapter.operation(1).unwrap();
        assert_eq!(
            op.program(0, 0, &[0; 1024]),
            Err(CallbackError::BudgetExhausted)
        );
        assert_eq!(op.counts().total(), 0);
    }
    drop(adapter);
    assert!(disk.calls.is_empty());
}

#[test]
fn exact_adr_ceiling_and_fresh_operation_budgets_count_every_attempt() {
    let mut disk = Disk::new(0, 8);
    let mut adapter = BlockAdapter::new(&mut disk, 0, 8, false).unwrap();
    for _ in 0..2 {
        let mut op = adapter.operation(MAX_OPERATION_COMMANDS).unwrap();
        for _ in 0..MAX_OPERATION_COMMANDS {
            op.read(0, 0, &mut [0; 512]).unwrap();
        }
        assert_eq!(op.counts().total(), u64::from(MAX_OPERATION_COMMANDS));
    }
    assert!(!adapter.quarantined());
    let mut op = adapter.operation(1).unwrap();
    op.sync().unwrap();
    assert_eq!(op.sync(), Err(CallbackError::BudgetExhausted));
}

#[test]
fn read_only_operations_and_canceled_clean_admission_never_write_or_flush() {
    let mut disk = Disk::new(0, 8);
    let mut adapter = BlockAdapter::new(&mut disk, 0, 8, true).unwrap();
    drop(adapter.operation(1).unwrap());
    {
        let mut op = adapter.operation(1).unwrap();
        assert_eq!(op.program(0, 0, &[0; 512]), Err(CallbackError::ReadOnly));
        assert_eq!(op.erase(0), Err(CallbackError::ReadOnly));
        op.sync().unwrap();
        op.read(0, 0, &mut [0; 512]).unwrap();
        op.sync().unwrap();
        assert_eq!(
            op.counts(),
            CommandCounts {
                reads: 1,
                writes: 0,
                flushes: 0
            }
        );
    }
    assert!(!adapter.quarantined());
    drop(adapter);
    assert_eq!(disk.calls, [Command::Read(0)]);
}

#[test]
fn cancellation_after_program_or_erase_never_flushes_and_seals_future_operations() {
    for erase in [false, true] {
        let mut disk = Disk::new(0, 8);
        let mut adapter = BlockAdapter::new(&mut disk, 0, 8, false).unwrap();
        {
            let mut op = adapter.operation(9).unwrap();
            if erase {
                op.erase(0).unwrap();
            } else {
                op.program(0, 0, &[7; 512]).unwrap();
            }
        }
        assert!(adapter.quarantined());
        assert!(matches!(
            adapter.operation(9),
            Err(CallbackError::Quarantined)
        ));
        drop(adapter);
        assert_eq!(disk.calls.len(), if erase { 8 } else { 1 });
        assert!(!disk.calls.contains(&Command::Flush));
        assert!(disk.media.iter().all(|sector| *sector == [0x55; 512]));
    }
}

#[test]
fn adapter_and_operation_metadata_stay_bounded_without_embedded_payloads() {
    assert!(core::mem::size_of::<BlockAdapter<&mut Disk>>() <= 32);
    assert!(core::mem::size_of::<BlockOperation<'_, &mut Disk>>() <= 32);
    // These sizes exclude the device, caller buffers and the provider caches.
    // They are metadata bounds, not a stack high-water or VM measurement.
}

#[test]
fn synced_guard_can_be_reused_but_a_later_unsynced_write_rearms_quarantine() {
    let mut disk = Disk::new(0, 8);
    let mut adapter = BlockAdapter::new(&mut disk, 0, 8, false).unwrap();
    {
        let mut op = adapter.operation(2).unwrap();
        op.program(0, 0, &[1; 512]).unwrap();
        op.sync().unwrap();
    }
    assert!(!adapter.quarantined());
    {
        let mut op = adapter.operation(3).unwrap();
        op.program(0, 0, &[2; 512]).unwrap();
        op.sync().unwrap();
        op.program(0, 0, &[3; 512]).unwrap();
    }
    assert!(adapter.quarantined());
    drop(adapter);
    assert_eq!(disk.media[0], [2; 512]);
    assert_eq!(disk.pending[0], [3; 512]);
    assert_eq!(
        disk.calls,
        [
            Command::Write(0),
            Command::Flush,
            Command::Write(0),
            Command::Flush,
            Command::Write(0)
        ]
    );
}

#[test]
fn unwinding_disposes_a_dirty_guard_without_retry_or_flush() {
    let mut disk = Disk::new(0, 8);
    let mut adapter = BlockAdapter::new(&mut disk, 0, 8, false).unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut op = adapter.operation(2).unwrap();
        op.program(0, 0, &[7; 512]).unwrap();
        panic!("injected provider unwind");
    }));
    assert!(result.is_err());
    assert!(adapter.quarantined());
    drop(adapter);
    assert_eq!(disk.calls, [Command::Write(0)]);
    assert_eq!(disk.media[0], [0x55; 512]);
}
