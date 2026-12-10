# Modern VirtIO block profile

`genos-virtio-blk-pci-v1` selects VirtIO 1.2 CS01 (2022-07-01), sections
2.1–2.2, 2.4, 2.7, 3.1/3.3, 4.1 and 5.2. The implementation is
[`kernel/src/virtio_block.rs`](../kernel/src/virtio_block.rs).

| Property | Contract |
| --- | --- |
| PCI identity | Vendor `0x1af4`, modern block ID `0x1042` |
| Selected feature mask | `VERSION_1` (32), `BLK_F_FLUSH` (9): `0x0000000100000200` |
| Device policy | Writable device required; read-only property (5) rejects startup |
| Other offered features | Declined, including multiqueue, topology, discard, write-zeroes, packed rings, indirect descriptors, event index and notification data |
| Queue | Queue 0, eight split-ring entries, one outstanding chain |
| Requests | One 512-byte sector read/write, or FLUSH; 16-byte request header, 1-byte status |
| Completion | Exact next used index, head ID 0 and written length 513 for successful read or 1 for write/flush/error status |
| Bounds | Capacity read with three configuration-generation attempts; 100,000 samples per synchronous operation; caller-supplied reset sample budget |
| Interrupts | Polling; queue interrupt suppression requested; no MSI-X vector assigned |
| DMA | One permanent page, trusted coherent x86_64 identity-mapped device; no IOMMU containment claim |

`BlockDevice` implements the existing `SectorIo` interface. Reads copy output
only after successful completion validation. A write/flush error may occur after
the device performed its operation. Failed/malformed completion, unexpected
device status, or timeout disables further I/O; late completion cannot restore
readiness. CPU memory is not cleared while quiescence is unknown.

`stop` requests reset and clears queue and buffer fields only after zero status is
observed. Stop outcome is sticky: after reset timeout, every further stop,
restart, initialize or removal attempt performs no configuration I/O and cannot
clear quarantined DMA, including after a late zero status. `restart` allows at most four attempts using that same page, requires
successful reset before rearming startup, then repeats exact feature/geometry/
queue/DRIVER_OK admission. A failed reset consumes an attempt. Exhaustion does
no device I/O and leaves the existing owner state intact. `remove` is sticky
logical removal: subsequent I/O, initialize and restart are denied, even when
reset failed. Neither drop nor removal releases the permanent DMA allocation.
This profile does not support hotplug or physical-memory reclamation.

The PCI adapter accepts already admitted BAR-backed regions. Its unsafe
constructor requires lifetime, extent, mapping, coherence and exclusive ownership
proof from discovery. The selected QEMU TCG profile supplies identity-mapped
volatile MMIO accesses; this is not evidence that physical-platform PAT/MTRR
attributes are uncached. Physical MMIO mapping/cache policy remains unqualified.
It checks common alignment/overflow, device alignment/
overflow, queue availability and enablement, bounded notification addressing,
queue size/readback and stable capacity. It is not itself a PCI scanner. Queue publication is an unsafe adapter operation:
its caller must supply the aligned fields of a permanently pinned, exclusively
owned coherent DMA queue. `BlockDevice` supplies those fields from its consumed
static allocation after completed reset.

## Criteria and retained executable evidence

`cargo test -p kernel --lib virtio_block` executes the production request,
completion, reset and PCI register helpers against synchronous host-RAM devices:

| Criterion | Retained test in `virtio_block::tests` |
| --- | --- |
| IN/OUT/FLUSH wire layout, descriptor direction, sector boundary and ring wrap | `read_write_flush_and_wrapping_rings_use_real_wire_layout` |
| Not-ready, range and outstanding-request exhaustion; no output copy/publication | `admission_denials_preserve_output_and_do_not_publish` |
| Missing FLUSH/VERSION_1, RO, unstable/zero capacity and unavailable queue | `initialization_rejects_missing_features_readonly_bad_geometry_and_queue` |
| Malformed ID, index advance, short/oversized used length and non-success status | `malformed_ids_indices_lengths_and_status_quarantine_without_copy` |
| Timeout budgets, late completion, failed reset preservation, acknowledged reset scrub | `timeout_and_late_completion_preserve_dma_until_confirmed_terminal_reset` |
| Startup reset exhaustion stays terminal across stop/restart/remove, including late zero without register I/O | `startup_reset_exhaustion_denies_every_later_lifecycle_without_io` |
| Duplicate idle completion cannot republish descriptors | `duplicate_idle_completion_fails_before_republishing` |
| Actual PCI register queue setup, undersized/enabled queues and notify extent denial | `pci_adapter_programs_admitted_queue_and_checks_notify_extent` |
| Fixed descriptor address/length/direction/next corruption rejects completion | `changed_fixed_descriptor_chain_cannot_authorize_completion_copy` |
| Unexpected status cannot regain readiness | `unexpected_device_status_permanently_denies_request_reuse` |
| Four-attempt restart budget, same-page ownership and sticky removal denial | `restart_requires_quiescence_and_reuses_one_permanent_page` |

Host-RAM tests do not establish hardware DMA ordering or storage durability.
The [H-VM evidence map](VIRTIO_PROFILE.md) retains QEMU execution on clean
`a6693a3`: [read/write/flush, restart and logical removal](evidence/hvm/full-a6693a3/vm/normal/serial.txt),
with [host backend extent/hash checks](evidence/hvm/full-a6693a3/vm/normal/result.json).
General unplug,
reclamation, noncoherent platforms and physical devices remain outside this
reference profile. ATA PIO remains the separately labeled legacy filesystem
backend until its replacement is independently verified.
