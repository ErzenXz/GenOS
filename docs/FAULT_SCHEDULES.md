# Deterministic fault schedules (F6.4)

F6.4 expands bounded deterministic failure composition on the existing single-BSP
reference implementation. The acceptance checklist below follows the roadmap's
remaining list, including recovery that fails a second time. Host tests exercise
production algorithms through their explicit device, allocation and copy seams;
they do not substitute for the separate real CPU/device QEMU boundaries.

## Acceptance checklist

All rows require retained passing local output with source identity before the
roadmap checkbox can close. At this source step the new tests pass during
development; committed-source evidence and full-system regression are pending.

| Criterion | Production path and required assertion | Retention status |
| --- | --- | --- |
| [ ] Allocation failures around mutations | `Heap` + `FrameAllocator` + `Ledger`: all eight map cutoffs before allocation, after grant allocation and after binding, twice; original mapping survives, exact accounting, stale grants denied; physical and logical exhaustion, cleanup and reuse | Pending committed-source run |
| [ ] User-copy failure after authority validation | `StreamPool::read_copy` invokes `Plan::resolve` after handle/owner validation; either page can fail twice without consuming bytes or modifying the destination; success returns original bytes, wrong authority cannot enter callback | Pending committed-source run |
| [ ] Cancellation and stale completion | Cancel/rearm readiness waits around failed copies; old tokens cannot cancel replacements; owner close reclaims slots and preserves stale denial. Network cancellation uses the production UDP/TCP/passive cancellation paths | Pending committed-source run |
| [ ] Partial I/O, power loss and recovery failing again | Existing seeded production cache/commit/mount schedules: torn writes, partial/reordered flushes, two failed partial recovery reads and two failed repairs; independent image decoder agrees with complete recovered namespaces | Pending rerun and retained decoder output |
| [ ] Packet corruption, loss, reordering and zero window | Production TCP parser/state machine: truncated/corrupt frames rejected, duplicated reordered tail held while head is lost, exact ordered delivery after head recovery; zero-window send does not advance; window reopen fails and replacement fails again; retransmit ceiling exhausted twice, no remaining stream owner | Pending committed-source run |
| [ ] IRQ delay, nesting and recovery rejection | Production `ExecutionState`, `ScopedCell`, `InputState` and `Clock`: generated delayed deliveries, repeated nested/order/borrow refusal, independent FIFO/drop oracle, saturation, no duplicate polling ticks, final drain and scope reuse | Pending committed-source run; real IRQ boundary evidence retained under `evidence/f5/` |
| [ ] Device-reset schedules | Production `VirtioNet::fail/stop_with`: completion on last poll or one poll too late; subsequent failures and late completion cannot re-poll, transmit, mutate DMA or reacquire its permanent claim; exact reset budget | Pending committed-source run |
| [ ] Cross-subsystem recovery failing again | Snapshot transported through bounded stream chunks with two failed copies and canceled/replaced wait; real storage restore fails twice, then succeeds after another complete transfer; power-cut/remount selects complete old/new state, session data survives, scratch/candidate/cache cleared, retry budget stays exhausted after success | Pending committed-source run |
| [ ] Determinism and regression | Fixed seeds/generator vectors, exact IRQ trace replay, storage boundary trace replay, explicit operation/seed diagnostics; new tests run in ordinary kernel library suite; full `cargo xtask test` on clean committed source | Pending full-system run |

## Replay and bounds

Run `cargo test -p kernel --lib schedule -- --nocapture --test-threads=1` for
all schedule tests, or use the following narrower filters:

| Family | Test filter | Bounded inputs |
| --- | --- | --- |
| Allocation/copy/cancel | `ownership_schedule` | SplitMix64-v1 seeds 0, 1, 2, 7, 31, 63, 18446744073709551614, 18446744073709551615; 192 allocation cases and 384 failed map attempts |
| IRQ | `irq_schedule` | xorshift64-v1 seeds 1, 2, 3, 17, 64, 255, 3940, 18446744073709551615; 128 steps each, exact trace replay twice |
| TCP | `network::schedule_tests` | xorshift32-v1 seeds `0xf6040001`, `0xf6040002`, `0xf604ffff`, `0xffffffff`; each includes every fault family |
| Reset | `reset_schedule_tests` | Seeds `0xf6041001`, `0xf6041002`, `0xf604ffff`, `0xffffffff`, each with last-poll completion and timeout |
| Transport + restore | `cross_subsystem_schedules` | Seeds 0 through 175; both error sides at all 44 write/flush boundaries in both cache modes, two failed restores and a successful third |
| Storage | `storage_under_test::commit_tests::schedules` | SplitMix64-v1, default seeds 0 through 63, explicit u64 seed/count and wrapping boundary seeds |

The seed lists are retained regression inputs in
[`ownership_schedule_tests.rs`](../kernel/src/ownership_schedule_tests.rs),
[`irq_schedule_tests.rs`](../kernel/src/irq_schedule_tests.rs),
[`network_schedule_tests.rs`](../kernel/src/network_schedule_tests.rs),
[`device_reset_schedule_tests.rs`](../kernel/src/device_reset_schedule_tests.rs)
and [`recovery_schedule_tests.rs`](../kernel/src/recovery_schedule_tests.rs).
Each can be replayed with its test filter on the recorded source; no random
host time or external server selects a host schedule. IRQ and storage also
compare complete replay traces. The [storage runner](STORAGE.md#seeded-recovery-schedules-f64)
retains operation traces and independently decoded image expectations.

## Scope and rollback

These tests compile the production bounded state machines and existing hardware
adapters with injected inputs. Allocation tests do not install PTEs or execute
user pointers. IRQ schedules do not execute IF/IRET; the separately tracked
[F5 IRQ proofs](IRQ_GUARDS.md#october-20-retained-close-out) cover those boundaries.
Packet tests use a memory Ethernet device; reset tests use exclusive permanent
DMA claims and aligned RAM/MMIO stand-ins, without hardware DMA. An exposed DMA
claim remains intentionally quarantined after reset or drop; the test does not
claim it has been reclaimed. Storage power loss is the documented bounded device
model, with the independent decoder, rather than physical power-loss testing.

The full system suite supplies real Ring 3 allocation/copy/cancellation, storage,
VirtIO/network and process cleanup checks on the recorded QEMU environment.
No physical hardware, SMP, all interleavings, long-run duration, general Internet
or latency qualification is implied by this finite campaign. Those remain in
their existing roadmap gates. The added schedule modules are `cfg(test)` only;
release behavior, ABI and media format do not change. Reverting this slice
removes tests without a media migration or production rollback procedure.

The new device reset test's unsafe block is limited to its exclusively claimed,
initialized permanent DMA allocation and live aligned RAM common-config fixture.
No real device or concurrent handler can access those objects; assertions inspect
initialized fields and never structure padding. The lexical inventory records
this host-test site; it does not certify unrelated unsafe code.
