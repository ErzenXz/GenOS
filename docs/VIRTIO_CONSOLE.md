# Modern VirtIO console profile

`genos-virtio-console-pci-v1` pins VirtIO 1.2 CS01 (01 July 2022), sections
2.1–2.2, 2.4, 2.7, 3.1, 4.1 and 5.3. The bounded subset is the single-port
console: modern PCI ID `0x1043`, `VIRTIO_F_VERSION_1` only, split receive queue
0 and transmit queue 1. SIZE, MULTIPORT, EMERG_WRITE, packed rings, indirect
descriptors, event-index, access-platform and ring-reset features are declined.
No device configuration fields or control queues are consumed.

`kernel/src/virtio_console.rs` provides the executable polled byte interface.
The caller admits PCI identity, capability extents and bus mastering before
constructing the driver. It supplies exclusively owned, permanently reserved,
identity-mapped coherent DMA storage and retained common/notification mappings.
The MMIO assumption is the trusted QEMU x86_64 TCG reference. PCI admission
checks identity and effective supervisor writable mappings; it does not qualify
physical cache attributes, PAT/MTRR configuration or noncoherent platforms.
The driver uses the shared one-shot reset/feature negotiation contract, admits
at least eight queue entries, programs queue addresses and checks DRIVER_OK
before notification. Notifications use the checked capability address helper.
The two eight-entry queues each expose descriptor zero only, with one 256-byte
buffer. One transmit may be pending; a second write returns `Full` without
changing the pending bytes. Oversize and empty writes return `TooLong`.
Reads retain a completed input when the caller's output is too small, and
repost only after copying the entire completion. Empty reads return zero.

Completion admission requires a used-index delta of exactly one, descriptor
zero, valid direction/address/length and no chain. TX completion length must be
zero. Invalid or unsolicited completions permanently deny subsequent byte I/O
and set FAILED. Acquire/release fences order used admission and available
publication on the coherent x86 reference. Polling avoids IRQ dependencies and
does not claim a latency or wall-clock timeout guarantee.

`stop(polls)` performs one reset attempt per active lifecycle. Zero or exhausted
sampling budgets return `Timeout`; repeated stop calls retain the first result
and do no configuration I/O. Observed zero establishes quiescence for the
trusted reference device and clears retained queue and buffer fields. Startup reset
exhaustion also permanently denies later stop/restart/remove register I/O,
including after a late zero. Only a successful stop admits `restart(polls)`, with
four restart attempts per permanent owner in addition to initial startup. Each
restart performs fresh feature negotiation before clearing/publishing queues.
Timeout, a late zero, exhausted restart budget and logical `remove(polls)` deny
restart without configuration I/O or DMA writes. Removal is sticky regardless
of its reset result. No operation frees permanent DMA storage or unmaps/removes
the PCI function; the PCI owner retains mappings while device access is possible.
No IOMMU, noncoherent host, physical device or SMP qualification is implied.

## Criteria and retained evidence

| Criterion | Source/evidence |
| --- | --- |
| Pinned spec, features and queue/byte interface | This document; `virtio_console::{FEATURES, Console, Dma}` |
| Negotiation before publication | `Console::initialize`; shared `virtio_profile::Startup` host tests |
| Split layout and DMA alignment | `queue_layout_matches_split_ring_alignment` |
| Bounded output/exhaustion and 16-bit index wrap | `transmit_exhaustion_completion_and_wrap_reuse` |
| RX ownership, undersize output and repost | `receive_small_output_retains_completion_then_reposts_once` |
| Wrong ID, length, index jump/stale index deny reuse | `malformed_used_state_quarantines_without_buffer_reuse` |
| Idle/duplicate completion and descriptor corruption | `duplicate_idle_completion_and_descriptor_corruption_fail_closed` |
| Acknowledged reset scrubs; zero budget preserves permanent-buffer contents | `reset_scrubs_only_after_acknowledgement_and_requires_explicit_restart` |
| Startup reset exhaustion denies later lifecycle register I/O and scrubbing | `startup_reset_exhaustion_denies_lifecycle_io_and_preserves_bytes` |
| Successful-reset admission and four-attempt restart bound | `restart_requires_observed_reset_and_has_lifetime_budget` |
| Timeout, late zero/completion and sticky removal deny reuse without I/O | `unknown_reset_and_removal_deny_restart_without_io_even_after_late_zero` |
| Queue-size/enabled/notification extent rejection | `queue_admission_rejects_undersize_enabled_and_notification_extent` |

Targeted command: `cargo test -p kernel --lib virtio_console`. Host fixtures
exercise production queue logic with host RAM as DMA/register storage; their
plain register fixture does not emulate feature banking or successful two-queue
PCI selection. Live startup, two distinct byte exchanges, acknowledged restart
and logical removal passed on clean `a6693a3`; the [normal trace](evidence/hvm/full-a6693a3/vm/normal/serial.txt)
and [received console bytes](evidence/hvm/full-a6693a3/vm/normal/console.txt) are
retained with the [profile evidence map](VIRTIO_PROFILE.md). Faulted device DMA
visibility and reset-delay behavior are not established by these fixtures.
Physical hot-unplug, dynamic reclamation and faulted hardware reset remain
outside this permanently reserved profile.
