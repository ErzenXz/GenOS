# Deterministic fault schedules (F6.4)

F6.4 expands bounded deterministic failure composition on the existing single-BSP
reference implementation. The acceptance checklist below follows the roadmap's
remaining list, including recovery that fails a second time. Host tests exercise
production algorithms through their explicit device, allocation and copy seams;
they do not substitute for the separate real CPU/device QEMU boundaries.

## Acceptance checklist

All rows have retained passing local output on clean source
`dbf9372254874ca92e4c2ece64c1ab14f0cb7b56`. The
[machine-readable index](F64_CLOSE_OUT_EVIDENCE.json) records each criterion,
source identity, original system manifest and retained artifact hash. This is
**Implemented, local evidence**, with the model/hardware boundaries below.

| Criterion | Production path and required assertion | Retention status |
| --- | --- | --- |
| [x] Allocation failures around mutations | `Heap` + `FrameAllocator` + `Ledger`: all eight map cutoffs before allocation, after grant allocation and after binding, twice; original mapping survives, exact accounting, stale grants denied; physical and logical exhaustion, cleanup and reuse | [Host campaign](evidence/f6.4/schedules.txt): 192 allocation cases, 384 failed map attempts; full suite's `serial-memory` manifest and real Ring 3 allocation proofs in the index |
| [x] User-copy failure after authority validation | `StreamPool::read_copy` invokes `Plan::resolve` after handle/owner validation; either page can fail twice without consuming bytes or modifying the destination; success returns original bytes, wrong authority cannot enter callback | [Ownership schedules](evidence/f6.4/schedules.txt), plus full suite's `serial-memory` user-copy proof |
| [x] Cancellation and stale completion | Cancel/rearm readiness waits around failed copies; old tokens cannot cancel replacements; owner close reclaims slots and preserves stale denial. Production UDP/TCP/passive cancellation rejects retired replies and stale peers, including failed recovery transmissions | [Host schedules](evidence/f6.4/schedules.txt); retained real [process/VFS cancellation](evidence/f6.4/process-vfs-cancellation/manifest.txt) and network system cases |
| [x] Partial I/O, power loss and recovery failing again | Existing seeded production cache/commit/mount schedules: torn writes, partial/reordered flushes, two failed partial recovery reads and two failed repairs; independent image decoder agrees with complete recovered namespaces | [64-seed manifest](evidence/f6.4/storage-64/manifest.json), [wrapping replay](evidence/f6.4/storage-wrap/manifest.json): 198 comparisons; [retained-image reconstruction audit](evidence/f6.4/retained-audit.txt) |
| [x] Packet corruption, loss, reordering and zero window | Production TCP parser/state machine: truncated/corrupt frames rejected, duplicated reordered tail held while head is lost, exact ordered delivery after head recovery; zero-window send does not advance; window reopen fails and replacement fails again; retransmit ceiling exhausted twice, no remaining stream owner | [TCP host schedules](evidence/f6.4/schedules.txt); both actual QEMU network variants passed in the full run |
| [x] IRQ delay, nesting and recovery rejection | Production `ExecutionState`, `ScopedCell`, `InputState` and `Clock`: generated delayed deliveries, repeated nested/order/borrow refusal, independent FIFO/drop oracle, saturation, no duplicate polling ticks, final drain and scope reuse | [IRQ trace replays](evidence/f6.4/schedules.txt); real entry/delivery boundaries in the tracked [F5 proofs](IRQ_GUARDS.md#october-20-retained-close-out) |
| [x] Device-reset schedules | Production `VirtioNet::fail/stop_with`: completion on last poll or one poll too late; subsequent failures and late completion cannot re-poll, transmit, mutate DMA or reacquire its permanent claim; exact reset budget | [Eight reset cases](evidence/f6.4/schedules.txt), with repeated post-reset failures and permanent-claim denial |
| [x] Cross-subsystem recovery failing again | Snapshot transported through bounded stream chunks with two failed copies and canceled/replaced wait; real storage restore fails twice, then succeeds after another complete transfer; power-cut/remount selects complete old/new state, session data survives, scratch/candidate/cache cleared, retry budget stays exhausted after success | [176 transport/restore schedules](evidence/f6.4/schedules.txt); full run also passed actual VM recovery-transfer `failed-flush`, `failed-repair` and `host-stop` cases, indexed with their raw logs |
| [x] Determinism and regression | Fixed seeds/generator vectors, exact IRQ trace replay, storage boundary trace replay, explicit operation/seed diagnostics; new tests run in ordinary kernel library suite; full `cargo xtask test` on clean committed source | [24 tests selected by the schedule filter](evidence/f6.4/schedules.txt), [runner negative tests](evidence/f6.4/storage-harness.txt), [complete passing full run](evidence/f6.4/full-suite-retry-4.txt) and [exit/source record](evidence/f6.4/campaign.json) |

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

## Retained result and reconstruction

The [accepted full run](evidence/f6.4/full-suite-retry-4.txt) passed in 1,387.777
seconds on clean `dbf9372`: 572 kernel library tests, 93 xtask tests, the remaining
ABI/bootloader/shell tests, validation storage/network, SDK, memory faults, all
52 CPU protection probes, normal debug/release boots, recovery/session failure,
scripting, pipelines, power and final console workflow. The index records the
actual `genos-q35-tcg-v4` environment, Rust 1.97.0, QEMU 11.1.2 and firmware
identity through the original case manifests. This is local execution, with no
remote integration or release-level promotion claimed.

The [process/VFS transcript](evidence/f6.4/process-vfs-cancellation/serial.log)
contains exactly one each of `USER_ASYNC_CANCELLATION_OK`,
`USER_ROLLBACK_CANCELLATION_OK`, `USER_SUPERVISOR_PENDING_CANCEL_OK` and
`USER_FILE_TOOLS_CANCEL_OK coordinator=stale-drop`. These inherited production
probes cover the process/VFS boundaries; the new host cancellation schedules
cover bounded streams and UDP/active-TCP/accepted-stream replacement work.

Four earlier full attempts remain failed evidence: two missed serial input's
unchanged 30-second deadline while guest lifecycle work progressed; one could
not bind TCP port 18080; the fourth reached validation pipelines but missed the
unchanged 90-second budget at step 110 of 122 while command input progressed.
No specific cause of the deadline misses is established. Isolated pipelines,
power and console then passed, followed by the complete accepted run. Source,
ports, deadlines, validators and budgets were unchanged. The campaign also
retains a failed isolated serial check, an isolated network run with quota-probe
exits (240) after reusing an interrupted-validation test disk, and a memory lane
that timed out during lifecycle work. The network failure's cause is not
established. None is promoted to passing evidence.

Formatting, documentation links, dependency checks, lexical inventory and
production-library Clippy passed. An additional
[`cargo clippy -p kernel --lib --tests -- -D warnings`](evidence/f6.4/optional-test-clippy.txt)
reports 11 inherited `drop_non_drop` diagnostics in `storage_device_tests.rs`
and the preexisting adapter-drop test in `storage_tests.rs`. No diagnostic points
to the added modules. This extra lint invocation is recorded separately from
the passing full test and production Clippy lane; no lint allowance was changed.

Original build-relative paths remain in manifests. Their text artifacts are
retained under `evidence/f6.4/system/` with the same relative hierarchy, including
failed attempts. Boot/ELF binaries, source archives and disposable VM disks are
regenerable and removed after retention; manifests retain their original hashes
and fixture patches. Every host storage corpus image is instead preserved
losslessly as zlib/base64 text, with its byte length and SHA-256, in `images.json`.
The 64-seed and wrapping campaigns perform 192 and six image/result comparisons;
seed zero intentionally appears in both. Their retained-image reconstruction
already passed the independent decoder again. Replay it without writing binary
images into the repository:

```sh
python3 - <<'PY'
from pathlib import Path
import base64, hashlib, json, shutil, subprocess, tempfile, zlib
for archive in sorted(Path('docs/evidence/f6.4').glob('storage-*/images.json')):
    with tempfile.TemporaryDirectory(prefix='genos-f64-replay-') as temporary:
        corpus = Path(temporary) / 'corpus'
        shutil.copytree(archive.parent / 'corpus', corpus)
        for name, entry in json.loads(archive.read_text()).items():
            raw = zlib.decompress(base64.b64decode(entry['zlib_base64'], validate=True))
            assert len(raw) == entry['bytes']
            assert hashlib.sha256(raw).hexdigest() == entry['sha256']
            (corpus / name).write_bytes(raw)
        subprocess.run(['cargo', 'xtask', 'check-storage-corpus', str(corpus)], check=True)
PY
```

The evidence-only follow-up changes documentation and retained records; the
tested source implementation remains `dbf9372`. All finite F6.4 criteria above
have local evidence. Earlier deadline misses remain recorded observations, not
a latency qualification or an explained/fixed regression.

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
