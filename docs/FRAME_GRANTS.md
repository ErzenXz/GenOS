# Physical frame grants and user mappings

## Decision and scope

A live bitmap bit previously proved only that somebody allocated an address.
The physical release interface now requires a private-field `Grant` carrying an
owner, monotonically increasing allocation generation, ledger slot and frame
kind. `AddressSpace` keeps its root grant and its own never-recycled owner identity.
Owner/grant identity remains a bounded F3 contract. The physical-alias policy
now seals the sole supervisor alias before publishing user read-only/executable
authority. The bounded kernel-buffer lease/device-pin policy below extends the
ledger; actual device quiescence remains a caller obligation.

The pure `frame_grant::Ledger` is the production authority check, exercised by
host tests. `memory` joins it to the existing physical bitmap inside one local
IRQ-masked BSP critical section. NMI/fatal handlers and other CPUs may not use it.
Private fields prevent safe callers from fabricating identities; copying a grant
copies the same authority, not a second frame. Every use revalidates the ledger.
The kernel remains trusted: this is not protection against arbitrary Ring 0 writes.

## Allocation, publication and retirement

1. Reserve ledger capacity and a non-wrapping generation before asking the bitmap
   for a frame. Zero the entire page before publishing its grant. Exhaustion
   returns `None` without a physical allocation or partially published identity.
2. A user page may be mapped only by its address-space owner. The root grant must
   still be live and inactive, the virtual address canonical/in the user range, and the frame
   unbound. W+X remains rejected. Table allocation failures unlink and return only
   the new table grants (inactive roots cannot retain translations from this build); the caller retains the unpublished leaf grant.
3. Publishing one user PTE records its exact virtual address and pins the grant.
   A second alias, a foreign owner, a stale generation or a pinned release fails
   before touching the frame. No general sharing or unpin-by-address interface exists.
4. Teardown refuses the active root and stale root authority. It validates the
   private tree and owner-frame count before mutation; an unpublished outstanding
   leaf is an error, rather than an excuse to release its owner root.
5. On the single admitted CPU, switching away reloads CR3. Bootstrap explicitly
   clears and reads back PCIDE and PGE; user leaves are not global. Every private
   edge is removed before its mapping pin/table grant is retired. Only then can
   release scrub the page and publish the bitmap free bit. A stale address-space
   copy cannot translate, allocate, destroy or activate a reused root.

The TLB choice deliberately avoids retained address-space translations. Intel's
[system-programming manual](https://cdrdv2-public.intel.com/868137/325462-089-sdm-vol-1-2abcd-3abcd-4.pdf),
section 4.10.4.1, specifies CR3 and CR4 invalidation behavior. It is the basis for
this bounded BSP policy, not evidence for SMP shootdown or device translation retirement.

The physical adapter's release and mapping-retirement operations remain unsafe:
callers must retire Rust references, direct-map uses and any device access. The
ledger can reject invalid authority and live user mappings; it cannot observe
arbitrary raw pointers or DMA. Kernel table rollback recovers grants only for the
explicit kernel owner; user-tree walks recover them only under a validated root.

## Bounds and alternatives

The bitmap still represents 8 GiB of usable pages across at most 64 regions.
There are now **8192 simultaneously live grants** (32 MiB of dynamically granted
4-KiB pages, including page tables). Reserved kernel/firmware/static device storage
is outside this count. This explicit live-allocation ceiling is lower than the
managed-address ceiling. Filling it produces bounded allocation failure and an
observable `grant_exhaustion` counter; it never silently discards usable regions.

The ledger occupies at most 328,000 bytes (host size regression enforced), in
addition to the 256-KiB bitmap and region metadata. Lookups and admission scan at
most 8192 records; owner accounting has the same bound. Latency under worst-case
occupancy is not qualified. A dynamically growing allocator or an indexed ledger
requires a separate resource/latency decision before general application heaps.

Keeping raw-address release would preserve the stale-address bug. Dense owner and
generation metadata for every potential 8-GiB page would consume tens of MiB even
when few frames are live. This bounded live ledger trades an explicit capacity
limit and linear lookup for smaller static metadata and testable failure behavior.
The allocation interface grants one order-0 page only, with no multi-call
contiguity promise. Kernel buffer leases and device pins use four additional
global use records. User owners now have a 64-frame ceiling including page tables; 256 ledger entries
are reserved against user admission. See [MEMORY.md](MEMORY.md) for pressure
and early-boot/runtime contracts.

## Explicit kernel buffers, sharing and device pins

`Kind::Buffer` is an order-0 kernel-owned allocation. User/table grants cannot be
shared or device-pinned, and buffer grants cannot become user PTEs. The tree-walk
`find` interface never recovers a buffer grant from an address. Only the original
allocation grant can authorize its release.

`share_buffer(grant, borrower)` issues one sealed `BufferUse` per distinct borrower.
Several cooperating kernel components may hold CPU leases concurrently.
`pin_device_buffer(grant, device)` instead issues an exclusive device use: any
existing CPU lease or device pin denies admission, and a device pin denies all
new CPU leases/pins. Peer identities come from `new_owner`; the kernel allocation
owner cannot be its own borrower/device. The frame remains charged to its original
owner; leasing neither allocates another frame nor transfers release authority.

There are **four outstanding uses globally**, shared by CPU leases and device
pins across all buffers. Admission fails without modifying existing uses when
this table fills. Allocation and use tokens consume the same non-wrapping generation
clock; generation exhaustion also fails before publication. `grant_exhaustion`
includes these use-admission failures. Invalid authority increments `grant_denied`;
live identity, use records, bitmap ownership and page bytes stay unchanged.

Every token binds the complete allocation grant, peer, independent use generation
and use kind. Copies name the same use. Exact token plus matching peer is required
for retirement: stale/replayed tokens cannot retire a later lease/pin even when the
same frame, borrower, device or use slot is reused. Release refuses any outstanding
use before its scrub callback. Token drop has no retirement effect; abandonment
keeps the frame pinned. Partial construction must explicitly retire all acquired
uses before release. Timeout, process exit, device failure or reset does not
implicitly revoke a use.

The memory adapter serializes this policy with the bitmap under the existing
BSP IRQ scope. `retire_buffer_use` is unsafe: the designated holder must first
retire every CPU reference/access or establish device quiescence and retire device
translations. The owner must suspend its own access while a device owns the buffer;
concurrent CPU leases must obey Rust aliasing rules. These tokens create no Rust
references, page-table aliases, DMA descriptors or IOMMU protection. They enforce
release lifetime for cooperating kernel components, not arbitrary Ring 0 accesses.
No dynamic driver currently consumes this interface. Existing VirtIO storage stays
[permanent](PERMANENT_DMA.md); hardware reset/removal, DMA coherence, user shared
mappings, raw-reference auditing and SMP remain open F3 work.

The durable policy and rollback boundary are recorded in
[ADR-0016](adr/0016-bounded-buffer-use-grants.md).

## Verification and compatibility

Host tests cover wrong owner/kind/address/slot, generation reuse, duplicate release,
mapping pins, aliases, exact retirement, capacity and generation exhaustion,
preparation failure, accounting and metadata size. Buffer regressions also cover
multiple leases, exclusive pins, wrong peer/kind/token, same-allocation re-leasing,
frame reuse, global use-table and generation exhaustion, failed preparation, exact
cleanup, and bitmap/byte preservation through denied releases. Denied operations
use a callback that panics if physical preparation is reached.

`cargo xtask test-memory` additionally requires:

```
FRAME_OWNERSHIP_READY stale=denied foreign=denied alias=denied pinned=denied reclaimed=true
FRAME_BUFFER_USE_READY shared=denied pinned=denied stale=denied exhausted=denied reclaimed=true
```

The probe uses the real mapper/allocator, poisons a page, rejects foreign and
noncanonical mapping without table allocation, rejects a second alias/pinned free,
checks the bytes and both roots, refuses active-root destruction, and proves stale
root/grant denial plus exact reclamation. Existing construction failure cutoffs,
process isolation, exception cleanup, CPU-state reuse and normal launch/kill/reap
exercise this same ownership path. The buffer probe poisons a real allocated
page, exhausts the lease table, rejects releases/foreign and stale retirement,
retires every lease/pin, verifies scrub and stale denial after physical reuse,
and returns to the exact live-frame baseline. Its device pin is simulated: no
hardware sees this buffer. Exact run results belong in VERIFICATION.md.

No userspace ABI, image-layout version or storage format changes. All production
callers migrate together; reverting requires reverting allocator, paging, loaders
and their fixture call sites together. No disk migration is involved. Physical permission changes and supervisor alias retirement are described in
[ADR0007](adr/0007-physical-alias-and-copy-authority.md) and
[TLB_RETIREMENT.md](TLB_RETIREMENT.md). The kernel rejects extra firmware aliases,
freezes bootstrap topology, and denies later user aliases/reprotection. CPU
qualification results remain separate from these implementation contracts.
