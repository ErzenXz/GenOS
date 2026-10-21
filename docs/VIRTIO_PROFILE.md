# Modern VirtIO network profile

`genos-virtio-net-pci-v1` pins [VirtIO 1.2 Committee Specification 01,
01 July 2022](https://docs.oasis-open.org/virtio/virtio/v1.2/cs01/virtio-v1.2-cs01.html).
The reviewed subset is sections 2.1–2.2 (status/features), 2.4 (reset), 2.7
(split rings), 3.1/3.3 (startup/cleanup), 4.1.2–4.1.4 (modern PCI identity,
capabilities/common configuration/notifications) and 5.1.3/5.1.6 (network
features/header). This is a scoped implementation baseline, not conformance
certification. No VirtIO 1.3 draft extension is selected.

| Property | Selected contract |
| --- | --- |
| Identity/transport | Vendor `0x1af4`, device `0x1041`, network class; PCI modern capabilities and MSI-X |
| Required and selected features | `VIRTIO_NET_F_MAC` (5), `VIRTIO_F_VERSION_1` (32); mask `0x0000000100000020` |
| Other offered features | Declined, including checksum/segmentation, mergeable buffers, control queues, multiqueue, packed rings, indirect descriptors, event index, notification data, access-platform and ring reset |
| Unexpected selected features | Reject unequal driver-feature readback before FEATURES_OK or queues |
| Queues | RX 0/TX 1, eight entries each, split layout; one in-flight TX buffer, eight RX buffers |
| Header/frame | Modern 12-byte header; 2048-byte backing buffers; stack frame bound 1518 bytes |
| Interrupts | One shared MSI-X entry, IDT vector 48 |
| Address/ownership | Coherent x86_64 identity-mapped DMA, permanent queues/RX and a dynamically pinned TX page, one CPU coordinator; trusted device |

The existing `FrameDevice` interface supplies init, MAC, bounded transmit and
receive. `virtio_profile.rs` now owns the startup feature/status contract; the
production PCI adapter accesses both feature banks using volatile MMIO.
Unknown offered features do not fail discovery: the driver writes only its
required subset. Missing requirements, unequal readback, rejected FEATURES_OK
or an unexpected status fail initialization and set FAILED. A retained `Startup` permits one reset/negotiation attempt per driver owner,
including after failure or a late zero status; repeated calls do no config I/O.
Startup reset polls at most 100,000 times before failure. This is a sample budget, not a wall-clock
guarantee. Queues are not cleared/published until reset and negotiation succeed.
The driver checks DRIVER_OK readback before its first notification and denies
TX/RX until ready. Queue notification writes must be aligned, non-overflowing
16-bit accesses within the advertised notification capability. A zero notify
multiplier is permitted; it denotes a shared notification address. Nonzero
multipliers must be even powers of two. Common configuration must be eight-byte
aligned for the current 64-bit queue-address accesses.

Failure preserves the permanent DMA claim, queue memory and buffer storage.
FAILED, a timeout, software drop or a late completion does not prove quiescence.
The [F3 TX consumer](F3_DEVICE_RETIREMENT.md) reclaims its dynamic page only after observed terminal reset; queues/RX remain permanent. There is no restart/removal or general reclaim operation. Existing
[TX](TX_QUEUE_OWNERSHIP.md) and [RX](RX_QUEUE_OWNERSHIP.md) quarantine policies
reject malformed used indices and prevent subsequent CPU buffer reuse.

Transitional PCI IDs and the legacy VirtIO transport are outside this profile.
NE2000 remains labeled `ne2000-pio-legacy-fallback`; ATA PIO storage and PIC
interrupt fallback remain legacy paths. The reference VM still uses
`virtio-net-pci,disable-legacy=on` and a separate ATA data disk. This change
neither changes the VM tool/machine version nor introduces VirtIO block/console.

## Retained local evidence and remaining criteria

`cargo test -p kernel --lib virtio_profile` executes the production helper:
delayed reset through the final permitted sample, zero/exhausted reset budgets,
exact status sequence, unknown offered bits declined, each missing required
feature, every one-bit readback corruption, FEATURES_OK refusal, reset/error/
unexpected status, notification extent/alignment/overflow and zero multiplier.

`cargo test -p kernel --lib network_device_under_test` retains the actual driver
completion fixture (RX/TX malformed indices, wrap, duplicates, wrong IDs/lengths,
timeout, late completion and denied reuse). A separate fixture checks denial
before readiness and after failure, unchanged packet/buffer/ring fields, and
irreversible claim exhaustion even after dropping the owner. These fixtures use
host RAM, not hardware DMA. QEMU success exercises normal hardware startup;
faulted startup/reset/feature cases currently have host evidence only.

H-VM remains partial: VirtIO block/console profiles, live reset/restart/removal,
faulted hardware startup, PCI BAR extent/mapping provenance and capability-chain
qualification remain open. [H-DMA](DMA_OWNERSHIP.md) now has host evidence for descriptor direction,
completion ordering, lost IRQs and repeated-reset denial; live quiescence and
faulted hardware visibility/reset evidence remain open; this profile supplies no IOMMU isolation or
physical-device qualification. Rollback restores the earlier driver/profile
together; no disk, application ABI or packet protocol migration is needed.
