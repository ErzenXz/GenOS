# Modern VirtIO reference profiles

H-VM is scoped to trusted, coherent, single-CPU x86_64 QEMU devices under TCG.
All profiles pin [VirtIO 1.2 Committee Specification 01, 01 July
2022](https://docs.oasis-open.org/virtio/virtio/v1.2/cs01/virtio-v1.2-cs01.html).
The reviewed common subset is sections 2.1–2.2 (status/features), 2.4 (reset),
2.7 (split rings), 3.1/3.3 (startup/cleanup), and 4.1 (modern PCI). Device
sections are 5.1 (network), 5.2 (block), and 5.3 (console). No 1.3 draft
extension is selected. This is an implementation baseline, not certification.

| Profile | Modern PCI ID | Exact selected mask | Interface and queues |
| --- | --- | --- | --- |
| `genos-virtio-net-pci-v1` | `0x1af4:0x1041`, network class | MAC (5), VERSION_1 (32): `0x0000000100000020` | `FrameDevice`, RX 0/TX 1, eight entries each; MSI-X vector 48 |
| [`genos-virtio-blk-pci-v1`](VIRTIO_BLOCK_PROFILE.md) | `0x1af4:0x1042` | FLUSH (9), VERSION_1 (32): `0x0000000100000200` | `SectorIo`, queue 0, eight entries; one 512-byte operation or flush, polling |
| [`genos-virtio-console-pci-v1`](VIRTIO_CONSOLE.md) | `0x1af4:0x1043` | VERSION_1 (32): `0x0000000100000000` | Single-port byte I/O, RX 0/TX 1, eight entries, 256-byte buffers, polling |

Other offered features are declined, including packed rings, indirect descriptors,
event index, notification data, access-platform and per-queue reset. Console
also declines MULTIPORT/SIZE/EMERG_WRITE. Block rejects read-only devices for its
writable profile. Network declines offloads, mergeable buffers, control queues
and multiqueue. It uses a modern 12-byte header, 2048-byte backing buffers, a
1518-byte frame ceiling, eight RX buffers and one active TX. Queues/RX are
permanent; the separate TX page is pinned until observed terminal reset.

## Admission and ownership

`virtio_profile::Startup` permits one attempt per startup token, including after
refusal or reset exhaustion; repeated calls perform no config I/O. Missing
requirements, unequal feature readback, rejected FEATURES_OK and unexpected
status fail startup. Each driver verifies DRIVER_OK before notification. Reset
and I/O poll counts are bounded samples, not wall-clock guarantees.

`virtio_pci` parses the complete bounded capability chain before returning MMIO
regions. It rejects malformed/truncated/unaligned/cyclic/overlapping chains,
duplicate required capabilities, incorrect identities, IO/reserved/high-half BAR
references, aperture overflow, overlapping register/table regions and missing
effective supervisor writable identity mappings. MSI-X admission bounds the full
table and pending-bit array. Notifications are aligned 16-bit writes inside the
capability; zero multiplier is allowed. Common config is eight-byte aligned.

`virtio_bus` runs in the exclusive boot owner before kernel DMA publication.
Firmware can leave bus mastering enabled after ExitBootServices. Sizing disables
and verifies IO/memory decoding and bus mastering, probes BAR masks, then restores
BARs and command on every path. Retained firmware allocations remain reserved
until startup reset completes. After admission memory decode and bus mastering
are enabled with legacy INTx disabled. Command writes use 16-bit accesses,
avoiding write-one-to-clear status replay. Arbitrary active-device reprobing is
unsupported. The active page-table walk establishes identity/permissions; TCG
MMIO behavior is the cache premise. Physical PAT/MTRR/cache qualification is
separate and is not inferred from volatile accesses.

Completion validates fixed descriptors, used-index advance, ID and written
length before CPU copy/reuse. Release publication and acquire completion order
the coherent queues. Timeout, FAILED, malformed completion, drop and late zero
status do not prove quiescence. Reset outcome is sticky, including startup
reset exhaustion; failed reset denies all
subsequent restart/reuse. Observed successful reset permits at most four restarts
in the same permanent DMA owner, with fresh negotiation/queue admission. Network
scrubs/frees its dynamic TX page before reconstruction; block/console clear queue
and buffer fields but retain permanent allocations. Logical removal attempts
reset and denies later I/O/restart, retaining storage even when quiescence is
unknown. Physical hot-unplug and dynamic
queue reclamation are outside these profiles. See [DMA ownership](DMA_OWNERSHIP.md),
[TX](TX_QUEUE_OWNERSHIP.md) and [RX](RX_QUEUE_OWNERSHIP.md).

## H-VM criteria and retained local evidence

The checklist records implementation and local evidence only. Remote integration
and broader H-DMA/H-PC qualification remain separate gates.

| Criterion | Implementation | Retained local evidence |
| --- | --- | --- |
| Reviewed spec, three identities, exact features, bounded interfaces | This contract and linked block/console contracts | [Host output](evidence/hvm/full-a6693a3/fulltest.txt): `each_modern_profile_selects_only_its_required_mask`; [VM identity/pins](evidence/hvm/full-a6693a3/vm/source.json) |
| Success, missing/refused/unexpected features and exhausted startup | Production `Startup` and driver adapters | Host output: `virtio_profile`, `virtio_block`, `virtio_console` and `denied_startup_never_programs_msix_publishes_queues_or_allocates_tx`; writable/RO/undersized queue VM cases below |
| PCI chain/BAR/notification and mapping admission before MMIO | `virtio_pci.rs`, `virtio_bus.rs`, `paging::admits_device_region` | Host output: all `virtio_pci::tests` and notification bounds; [modern execution](evidence/hvm/full-a6693a3/vm/normal/result.json), [transitional-ID refusal](evidence/hvm/full-a6693a3/vm/legacy-block/result.json) |
| Actual block read/write/flush and console bytes both directions | `SectorIo` and single-port console | [Normal result](evidence/hvm/full-a6693a3/vm/normal/result.json), [trace](evidence/hvm/full-a6693a3/vm/normal/serial.txt), [two distinct byte challenges](evidence/hvm/full-a6693a3/vm/normal/console.txt); disposable sector 3 with host backend extent/hash check |
| Live stop/reset/restart/removal within one owner | Three lifecycle implementations | Normal trace: block read after restart, second console exchange, network TX/RX after restart and removal denial; two acknowledged TX-page retirements |
| Negative completion, exhaustion and cleanup | Sticky startup/stop quarantine; four-restart budgets; permanent claims | Host output: linked block/console fixture maps and `network_device_under_test` tests, including startup timeout/late-zero lifecycle denial, acknowledged console scrub and exact TX scrub/free counts |
| Faulted device startup denies preferred-path success | Writable block policy, queue capacity, modern identity, network MSI-X requirement | [Read-only](evidence/hvm/full-a6693a3/vm/readonly-block/result.json), [small queue](evidence/hvm/full-a6693a3/vm/small-queue/result.json), transitional-ID and [no-MSI-X](evidence/hvm/full-a6693a3/vm/network-no-msix/result.json) refusals; [eight harness tests](evidence/hvm/closeout-host-314fa71/host-harness.txt) reject missing/duplicate/reordered markers and source/environment replacement |
| Legacy ATA/PIC explicitly labeled until replacement is proven | `STORAGE_PROFILE ata-pio-legacy`, `INTERRUPT_PROFILE pic8259-pit-legacy network=msix`, NE2000 fallback name | [Normal boot serial](evidence/hvm/full-a6693a3/legacy-normal-debug/serial.txt) and [manifest](evidence/hvm/full-a6693a3/legacy-normal-debug/manifest.txt); no VirtIO filesystem replacement claim |
| Complete committed-source regression gate | `cargo xtask test` includes isolated modern matrix | [Locked complete result](evidence/hvm/full-a6693a3/result.json), host/full output and five-case VM matrix on clean unchanged `a6693a35b4997a801cf7fb7849e13616a2f458d7` |

- [x] Profiles, admission and host negative/exhaustion/cleanup tests implemented.
- [x] Retain passing committed-source VM matrix and complete locked regression run.

The [close-out index](evidence/hvm/closeout-index.json) maps all nine criteria to
retained files, with artifact and implementation-source SHA256 values. Raw logs
retain their original bytes, including CR/ANSI sequences and trailing blank
lines; their hashes are not computed from normalized display text. The final
locked command passed on 2026-10-26 with a clean unchanged tree before and after;
its 6,864.87-second wall time includes a rounded 3,775-second machine-wide lock
wait. It passed 730 kernel and 106 build-tool host tests, the existing VM
regression suites and all five H-VM cases. The VM manifest records matching
Rust/QEMU/firmware pins and an unchanged image and environment.

Targeted [33 VirtIO tests](evidence/hvm/closeout-host-314fa71/host-virtio.txt),
[14 network fixtures](evidence/hvm/closeout-host-ac8a267/host-network.txt) and
[eight harness tests](evidence/hvm/closeout-host-314fa71/host-harness.txt) also pass.
[Development mutation checks](evidence/hvm/closeout-host-314fa71/mutations.json)
fail when startup-reset quarantine or acknowledged console scrubbing is removed;
they are explicitly recorded as dirty development fixtures. Strict production
[normal](evidence/hvm/closeout-host-ac8a267/clippy-kernel-result.json),
[validation](evidence/hvm/closeout-host-ac8a267/clippy-validation-result.json) and
[H-VM](evidence/hvm/closeout-host-ac8a267/clippy-hvm-result.json) kernel Clippy
passed on `ac8a267`, whose Rust sources are unchanged in `a6693a3`. The earlier
[complete `0afe43e` run](evidence/hvm/full-0afe43e/result.json) is retained with
its subsequent lint failure; `ac8a267` corrects the two H-VM-only helper feature
gates, and the final complete run above covers that correction.

Host fixtures use synchronous RAM and do not establish hardware DMA visibility.
The isolated `hvm-test` image halts before global network/VFS startup, uses only a
disposable block image, and never opens the user's normal data disk. Machine,
CPU, TCG and firmware pins inherit `tools/reference-vm.conf`; its extra device
topology is `genos-modern-virtio-tcg-v1`. The ordinary filesystem remains ATA and
the interactive console remains serial. H-VM defines and executes modern device
profiles; it does not migrate persistent files or replace PIC.

Faulted feature/reset observations beyond the live refusal cases retain host
evidence, not arbitrary faulty-hardware qualification. Physical hardware,
hostile devices, IOMMU isolation, noncoherent DMA, SMP, hotplug and unbounded
restarts remain separate gates. None is required for this bounded TCG profile.

## Reproduction and rollback

Run `cargo test -p kernel --lib virtio_` and
`cargo test -p kernel --lib network_device_under_test` for host fixtures.
`~/.genos-codex/fulltest cargo xtask test-virtio` runs the isolated VM matrix.
After committing, `~/.genos-codex/fulltest` runs the complete suite including that
matrix. Runtime artifacts go to `build/hvm-evidence/`; selected text/JSON evidence
is retained before regenerable build output is removed.

The matrix rejects dirty source and mismatched Rust/QEMU/firmware before device
execution, then checks the clean commit, image and environment remain unchanged.
Eight host harness tests cover marker order, missing/forged/duplicate markers,
source/environment admission, concurrent replacement and failed-case retention.

Rollback reverts the drivers, shared admission, validation mode and tests
together. No disk-format, application-ABI or network-protocol migration occurs.
