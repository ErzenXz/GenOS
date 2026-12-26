# Permanent VirtIO ownership and reusable storage

The sole permanent network claim holds CPU metadata. Discovery must obtain
its non-cloneable `DmaClaim` before PCI, PIO or MMIO access. A queue pin
identifies six separate grants, two split rings and four receive pages.
Each pair of RX descriptor IDs selects the two halves of one page. The TX
allocation pin occupies CPU-only padding in the transmit ring.

`try_claim` requires a static borrow and an irreversible atomic claim. Storage
cannot move or be destroyed while claimed. Failed initialization, unavailable
hardware, fallback, token drop and unwind never release the claim. A second
`NetworkDevice::discover` halts with
`NETWORK_DEVICE_INIT_REJECTED policy=halt` before hardware discovery. Each owner
also denies repeated `VirtioNet::init` before I/O. The outer network coordinator's
separate one-attempt guard remains in force.

The seven dynamic pages occupy 28,672 bytes in addition to the static
claim metadata. Descriptor capacity and packet bounds remain unchanged.
Legacy host fixtures retain their original arrays and alignment.

## Unsafe boundary

The primitive exposes raw pointers through a mutable token, never Rust references
to the payload. `PermanentDma<T>` is Sync only for Send payloads: its private
fields and one successful CAS permit exclusive CPU ownership transfer. The token
is Send for Send payloads, is neither Clone nor Sync, and has no release or
reinitialization operation. There is no unsafe Send implementation. All raw
pointer dereferences still require valid allocation bounds, access ordering and
CPU/device ownership; obtaining a pointer does not make those operations safe.

Initialization uses the [pinned modern network profile](VIRTIO_PROFILE.md):
bounded startup reset and exact feature admission precede queue clearing.
A reset timeout or negotiation failure never authorizes DMA reuse. [TX quarantine](TX_QUEUE_OWNERSHIP.md) and
[RX batch admission](RX_QUEUE_OWNERSHIP.md) retain their failure policies. A
software timeout, token drop or FAILED status does not establish DMA quiescence.
Failure alone never authorizes scrubbing or queue reconstruction; acknowledged
terminal reset separately permits the bounded H-VM same-owner restart. The
permanent allocation is never freed or returned to another owner. This is
CPU ownership and lifetime enforcement, not a physical-memory capability, mapping
proof, cache-coherence guarantee, hostile-device defense or IOMMU isolation.
[DMA ownership](DMA_OWNERSHIP.md) now checks fixed descriptor directions/extents,
TX completion visibility ordering and one-shot reset admission. PCI/MMIO admission,
physical address translation, broader reset/removal, hardware visibility, interrupt
timing and SMP still need broader qualification. F3.2, F4.2/F4.4,
F6.4 and H-DMA remain open.

## Evidence

Six pure tests exercise exclusive claim, irreversible drop/unwind, competing
threads with a Send-but-not-Sync payload, independent aligned allocations,
retained tail-byte provenance, denied-claim byte preservation and token movement.
They join the pinned Miri scope. Four compile-fail examples deny movable storage,
token cloning/sharing and a non-Send shared allocation. The production driver's
native fixture uses separate permanently live allocations and retains the actual
TX/RX regression assertions; it does not execute device DMA.

The software `network-device-repeat` VM fixture calls the driver directly after
the first unavailable network discovery, bypassing the outer initialization
guard. It requires the distinct driver refusal and rejects continuation, faults,
reset or stopped-QEMU substitutes. No NIC is attached. Archived source
`d203b4322a1d7a5440eff89aa6e6c5c6972ca4f4` reproduces the former second-discovery
continuation under `build/permanent-dma-old-counterexample/`; the current strict
validator rejects that execution. Qualification identities and results belong in
[the verification ledger](VERIFICATION.md).

The [original TX evidence](F3_DEVICE_RETIREMENT.md) predates dynamic queues.
The [H-VM lifecycle](VIRTIO_PROFILE.md) may allocate new pages under the
same permanent CPU claim only after acknowledged terminal reset. Startup or
stop reset exhaustion denies reconstruction permanently, including after
late zero. No physical-device quiescence or isolation is established here.
