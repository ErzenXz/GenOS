//! A bounded restore transport followed by two failed media publications.
//! These are production stream/copy and storage seams, not a syscall emulator.
use super::*;
use kernel::{
    capability::HandleTable,
    session::{RestartBudget, SHELL_RESTART_LIMIT},
    stream::{Readiness, StreamError, StreamPool},
};

fn transport(snapshot: &[u8; SLOT_BYTES], seed: u64) -> [u8; SLOT_BYTES] {
    let mut pool = StreamPool::<1, 64>::new();
    let mut reader = HandleTable::<1>::new();
    let mut writer = HandleTable::<1>::new();
    let (read, write) = pool.create((1, &mut reader), (2, &mut writer)).unwrap();
    let mut received = [0; SLOT_BYTES];
    let chunk = 1 + seed as usize % 64;
    let wait = pool.wait(&reader, 1, read).unwrap();
    assert_eq!(pool.poll(&reader, wait), Ok(Readiness::Pending));
    assert!(pool.cancel(&reader, wait));
    let replacement = pool.wait(&reader, 1, read).unwrap();
    assert!(pool.poll(&reader, wait).is_err());
    let mut sent = 0;
    let mut copied = 0;
    while copied < SLOT_BYTES {
        if sent < SLOT_BYTES {
            let end = (sent + chunk).min(SLOT_BYTES);
            let count = pool.write(&writer, 2, write, &snapshot[sent..end]).unwrap();
            assert!(count > 0 && count <= chunk);
            sent += count;
        }
        if copied == 0 {
            assert_eq!(pool.poll(&reader, replacement), Ok(Readiness::Ready));
            // Copy failure follows real stream authority validation; partially
            // modified destination bytes must not consume queued snapshot data.
            for _ in 0..2 {
                assert_eq!(
                    pool.read_copy(&reader, 1, read, 64, |bytes| {
                        received[0] = bytes[0];
                        false
                    }),
                    Err(StreamError::CopyFailed)
                );
            }
        }
        let count = pool
            .read(&reader, 1, read, &mut received[copied..])
            .unwrap();
        assert!(count > 0);
        copied += count;
    }
    assert_eq!(sent, SLOT_BYTES);
    assert_eq!(received, *snapshot);
    pool.close_owner(&mut reader, 1);
    pool.close_owner(&mut writer, 2);
    assert_eq!(pool.live_streams(), 0);
    // Cleanup allows exact capacity reuse and never resurrects the stale token.
    let (new_read, _) = pool.create((1, &mut reader), (2, &mut writer)).unwrap();
    assert_ne!(new_read, read);
    assert_eq!(pool.poll(&reader, replacement), Ok(Readiness::Closed));
    pool.close_owner(&mut reader, 1);
    pool.close_owner(&mut writer, 2);
    assert_eq!(pool.live_streams(), 0);
    received
}

#[test]
fn seeded_transport_and_recovery_fail_again_then_exhaust_retry_budget() {
    // Enumerate all 44 media-operation boundaries, both completion sides and
    // both cache policies; rotate transfer chunking by the same operation seed.
    for seed in 0..176u64 {
        std::println!("F64_CROSS_SUBSYSTEM_SEED seed={seed}");
        let mut disk = baseline(seed & 1 != 0);
        let mut fs = mounted_fs();
        let mut live = contents(b'b');
        let mut source = [0; SLOT_BYTES];
        assert!(fs.recovery_backup(&contents(b'c'), &mut source));
        let mut budget = RestartBudget::new();
        for attempt in 0..SHELL_RESTART_LIMIT {
            assert!(budget.reserve());
            let received = transport(&source, seed.wrapping_add(u64::from(attempt)));
            disk.operations.clear();
            if attempt < 2 {
                let at = (seed as usize / 4 + usize::from(attempt) * 17) % 44;
                disk.failure = Some((
                    at,
                    if seed & 2 == 0 {
                        Effect::Before
                    } else {
                        Effect::After
                    },
                ));
            }
            let mut scratch = [0x55; SLOT_BYTES];
            let mut candidate = contents(b'x');
            let outcome = fs.recovery_write_with(
                &mut live,
                Some(&received),
                &mut disk,
                &mut scratch,
                &mut candidate,
            );
            assert!(fs.read_only(), "seed={seed} attempt={attempt}");
            assert!(scratch.iter().all(|byte| *byte == 0));
            assert_eq!(candidate.count(), 0);
            assert!(fs
                .cache
                .entries
                .iter()
                .all(|entry| !entry.valid && !entry.dirty));
            if attempt < 2 {
                assert!(
                    matches!(outcome, RecoveryOutcome::Failed(_)),
                    "seed={seed} attempt={attempt} {outcome:?}"
                );
                assert_contents(&live, b'b');
            } else {
                assert!(
                    matches!(outcome, RecoveryOutcome::Restored { .. }),
                    "seed={seed} {outcome:?}"
                );
                assert_contents(&live, b'c');
                assert!(disk.queued.is_empty());
            }
            assert_eq!(received, source);
            disk.power_cut();
            let (_, mounted, reopened) = production_mount(&mut disk);
            assert!(mounted.generation >= 2);
            // A failed final publication may have reached media. It must select
            // one complete snapshot, never mixed transport/candidate bytes.
            let byte = if mounted.generation == 2 { b'b' } else { b'c' };
            assert_contents(&reopened, byte);
        }
        for _ in 0..16 {
            assert!(
                !budget.reserve(),
                "seed={seed}: success must not refund retries"
            );
        }
    }
    std::println!("F64_CROSS_SUBSYSTEM seeds=0..176 copies=2-failed-per-transfer recoveries=2-failed+success retry-budget=exhausted");
}
