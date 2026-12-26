# Physical frame grants and user mappings

## Decision and scope

A live bitmap bit previously proved only that somebody allocated an address.
The physical release interface now requires a private-field `Grant` carrying an
owner, monotonically increasing allocation generation, ledger slot and frame
kind. `AddressSpace` keeps its root grant and its own never-recycled owner identity.
Owner/grant identity remains a bounded F3 contract. The physical-alias policy
now seals the sole supervisor alias before publishing user read-only/executable
authority. The bounded kernel-buffer lease/device-pin policy below extends the
ledger; the VirtIO TX consumer below now establishes terminal reset before reclaiming its dynamic page.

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
   A second ordinary alias, a foreign owner, a stale generation or a pinned release fails
   before touching the frame. Imported RO/NX mappings use the separate bounded
   authority described below; no general unpin-by-address interface exists.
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
The VirtIO TX driver now consumes one lifetime pin for one order-0 page.
Its allocation pin blocks release across the queue lifetime; `TxQueue` separately
controls byte access. Exact valid descriptor completion permits the next CPU
write on the trusted coherent profile; it does not retire the allocation pin.
The owner stops byte access during each device-owned publication. Only a terminal
reset readback permits descriptor unlink, pin retirement, scrub and release.
Queues and RX storage now use [one additional group pin](PERMANENT_DMA.md). See
[F3 device retirement](F3_DEVICE_RETIREMENT.md) for the precise boundary and tests.
Other drivers, IOMMU containment, hardware removal and SMP remain open F3 work.
The current reusable-page consumer audit is recorded below.

The durable policy and rollback boundary are recorded in
[ADR-0016](adr/0016-bounded-buffer-use-grants.md).

## Read-only user sharing and revocation

`paging::map_shared_user_page` imports an existing read-only, non-executable
user leaf into another inactive address space. Both roots must be exact live
identities and inactive throughout one IRQ-masked BSP transaction. Writable or
executable source mappings, self-sharing and re-exporting imports are denied.
The source's sole supervisor alias remains read-only. This is a kernel mapping
API, with no userspace sharing syscall, transferable handle or writable sharing.

Four global `SharedMapping` records bind the complete source allocation grant,
borrower root grant, destination VA and independent nonwrapping generation. They
are separate from the four buffer-use slots. Each import charges one of the
borrower's 64 quota entries, alongside its actual frames; the original frame
stays charged to its creator. An import pins both the source frame and the
borrower's root. It never transfers allocation/release authority. Quota, token
capacity and generation failure publish no mapping. Failure at any of the three
borrower-table allocation positions unlinks/releases those new tables and cancels
only the exact reservation. Existing mappings and bytes remain intact.

`revoke_shared_user_page` requires the exact creator's primary mapping and the
exact borrower root/VA. It rejects active roots, foreign creators, duplicates and
stale identities, then unlinks the imported PTE before retiring its token. Empty
borrower tables remain owned until that root is destroyed. Borrower teardown
retires imports without restoring the source's writable supervisor alias or
freeing its frame. Creator teardown first prevalidates its entire own tree and
every exported root/leaf. It rejects an active borrower without mutation, revokes
all imported PTEs/tokens, then removes its own mapping, restores the supervisor
alias, scrubs and releases. No successful teardown leaves an exported raw address
usable through a live user mapping. Existing exit/fault/kill cleanup converges on
this address-space destructor after switching to the kernel root.

CR3 switch-away with PCID/PGE disabled retires inactive-root translations before
revocation. No second CPU can retain a borrowed mapping on this admitted profile.
`user_page` checks an import's exact pin and RO/NX leaf before copy admission;
copy-out rejects imported leaves before writing any byte. Code still trusts
Ring 0 raw accesses; shared tokens do not retire arbitrary kernel references.
The decision, rollback and limits are in
[ADR-0023](adr/0023-read-only-user-sharing.md).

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
FRAME_USER_SHARING_READY readonly=true authority=denied exhausted=denied quota=denied allocation_points=3 revoked=true cpu=remapped reclaimed=true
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

The sharing probe covers all three physical allocation cutoffs, quota failure
after partial borrower-table construction, occupied-VA rollback, token exhaustion,
foreign/self/re-export/active/stale denial, duplicate revocation, both teardown
orders, source scrub and real CPU reads of the imported VA and its replacement.
RO/NX evidence here consists of PTE admission and copy-out rejection; this new
probe does not perform Ring 3 write/execute fault tests against imported leaves.
The existing protection probes cover those CPU permission mechanisms separately.

No userspace ABI, image-layout version or storage format changes. All production
callers migrate together; reverting requires reverting allocator, paging, loaders
and their fixture call sites together. No disk migration is involved. Physical permission changes and supervisor alias retirement are described in
[ADR0007](adr/0007-physical-alias-and-copy-authority.md) and
[TLB_RETIREMENT.md](TLB_RETIREMENT.md). The kernel rejects extra firmware aliases,
freezes bootstrap topology, and denies implicit user aliases/reprotection. CPU
qualification results remain separate from these implementation contracts.

## F3.1/F3.2 acceptance checklist and retained evidence

This checklist expands the complete current F3.1/F3.2 roadmap text, including its
remaining-work paragraphs. **Implemented, local evidence:** F3.1 is closed for
the scoped current-profile criteria below. **Partial:** F3.2 remains open.
Dynamic TX adoption and clean-source VM qualification are recorded in
[F3 device retirement](F3_DEVICE_RETIREMENT.md). An unchecked software criterion
needs implementation, not external permission;
it is not labeled Blocked. The supported profile admits one BSP. Future SMP
shootdowns are specified separately and do not run on this profile.

The source tests below are retained in git. The historical
[result summary](F3_CLOSE_OUT_EVIDENCE.json) records the earlier slice's tested
source and failures. The read-only sharing continuation retains its
[clean-source results and hashed logs](evidence/f3-sharing/README.md) in git.
Full `cargo xtask test` passed on `78c7752` with a clean tree before and after;
the 20-test pinned Miri run and static/compile-fail checks passed on that source.
The first full run's no-HTTP failure is retained alongside the passing retry;
no historical failure is overwritten by a new result.
Earlier branch logs cited in VERIFICATION.md are historical; they were not
present in this fresh worktree and are not treated as fresh execution evidence.

### F3.1 — Owner identity, sharing and pinned buffers

| Criterion | Status and retained evidence |
| --- | --- |
| Grants carry enforceable owner identity. | [x] `frame_grant::tests::owner_kind_slot_and_address_forgery_cannot_release` rejects foreign owners before the physical callback; `mapping_pins_deny_release_and_aliases_until_exact_retirement` checks foreign mapping/retirement. `paging::run_ownership_probe` exercises the real adapter. |
| Grants carry allocation identity; stale reuse cannot regain authority. | [x] `reuse_rejects_stale_grant_before_memory_access`, `identity_counters_never_wrap` and `device_pin_is_exclusive_and_stale_pin_cannot_retire_repin` cover slot/address/use reuse and nonwrapping generations. Real-memory ownership and buffer probes poison reused pages and reject old tokens. |
| A physical address alone cannot authorize release. | [x] Two retained `Grant` compile-fail examples reject field construction and passing an integer to `Ledger::release`. `buffer_uses_reject_foreign_owner_kind_and_mapped_frames` denies address recovery of buffer authority; owner/kind/slot/address forgery tests deny physical preparation. |
| Define explicit sharing. | [x] The kernel-only lease policy above fixes ownership, peer identity, aliasing obligations, four-use capacity, exact retirement and denial behavior. `shared_buffer_requires_each_exact_lease_before_release` and both capacity tests cover admission, replay and cleanup. The next row records the separate user-mapping policy and evidence. |
| User shared mappings (explicit remaining criterion in the roadmap). | [x] Read-only NX cross-root sharing, root/allocation-bound tokens, quota charges, creator revocation and both teardown orders are implemented above. Five `frame_grant::tests::imported_*` regressions and `paging::run_shared_mapping_probe` cover authority, capacity/generation/quota failures, three table cutoffs, byte preservation and cleanup. The [retained clean-commit result](evidence/f3-sharing/result.json), [memory manifest](evidence/f3-sharing/memory-manifest.txt), [serial proof](evidence/f3-sharing/memory-serial.txt) and [Miri log](evidence/f3-sharing/miri.txt) identify the tested source. No sharing syscall or writable sharing is advertised. |
| Define pinned device buffers. | [x] Exclusive `BufferUse` device tokens prevent release and CPU sharing until exact-token retirement. `device_pin_is_exclusive_and_stale_pin_cannot_retire_repin`, global-capacity and byte-preservation tests, plus `FRAME_BUFFER_USE_READY`, cover the simulated pin policy. The token policy itself infers no hardware quiescence; the dynamic consumer below establishes the scoped reset boundary. |
| Dynamic-driver adoption (explicit remaining criterion in the roadmap). | [x] `VirtioNet` allocates/pins one TX page before DRIVER_OK. `dma_buffer::tests` covers exhaustion, rollback, stale authority and scrub; `dynamic_tx_page_retires_only_after_terminal_reset` executes the real driver through completion, timeout, terminal reset and late-zero denial. [Retained clean-source proof](evidence/f3-device/README.md) covers actual HTTP execution and native QEMU shutdown/reboot reset/reclamation before network stop, plus host fault schedules and pinned Miri. Queues/RX remain permanent; no arbitrary-device claim is inferred. |

### F3.2 — Retirement before scrub and reuse

| Criterion | Status and retained evidence |
| --- | --- |
| Retire references before scrubbing/reuse. | [x] The current-consumer audit below enumerates every production reusable-page allocator/release/raw-reference path plus validation-only direct reads. Zero/copy/table operations return values, not escaping references; the scrub borrow ends before the bitmap free bit. Sharing revokes imported aliases before source retirement. Source regressions cover unlink-before-free, copy bounds, pins, scrub and exact cleanup. This is a review of current admitted-BSP consumers, not prevention of arbitrary trusted Ring 0 writes; a new dynamic-buffer consumer requires its own lifetime proof before admission. |
| Retire user mappings before scrubbing/reuse. | [x] `paging::{unmap_heap_page,destroy_user_address_space,release_user_table}` require inactive exact roots, prevalidate private ownership, unlink entries, restore retired supervisor aliases, then retire pins and release. `FRAME_OWNERSHIP_READY`, all ten construction cutoffs and the 32-cutoff heap probe exercise denial, rollback and cleanup. |
| Retire translations before scrubbing/reuse. | [x] [TLB_RETIREMENT.md](TLB_RETIREMENT.md) specifies CR3 switch/readback with PCID/PGE disabled. `TLB_RETIREMENT_READY` reads the same VA in two roots and after physical reuse; the heap probe performs real same-VA loads after rejected unmap/remap. Active/stale root operations are denied. SMP is outside this admitted-BSP evidence. |
| Retire device use before scrubbing/reuse. | [ ] Implemented for the trusted coherent VirtIO TX page: terminal reset readback, descriptor unlink, exact pin retirement, scrub, release; timeout/FAILED/late status retain authority and bytes. [Device criteria](F3_DEVICE_RETIREMENT.md) map host fault cases and the QEMU power proof. RX/queues remain permanent; other drivers, device translations and physical quiescence qualification remain open. |
| Wrong-owner release preserves allocation state and bytes. | [x] Owner/kind/slot/address forgery tests use a panicking physical callback; real ownership probe verifies foreign denial, both roots and poisoned bytes. Diagnostic denial counters may increase. |
| Stale-generation release preserves allocation state and bytes. | [x] Grant/use reuse tests reject stale tokens before preparation; `denied_buffer_releases_preserve_bitmap_identity_and_every_byte` checks all bytes, live bitmap identity and eventual cleanup. Real hygiene/ownership/buffer probes repeat physical reuse. |
| Duplicate release preserves allocation state and bytes. | [x] `reuse_rejects_stale_grant_before_memory_access` denies duplicate free; hygiene and ownership probes check duplicate/stale release before and after physical reuse. Duplicate lease/pin retirement cannot remove another live use. |
| Aliased release preserves allocation state and bytes. | [x] Ordinary aliases are rejected; explicit read-only imports pin their source and root. `imported_mapping_denials_preserve_bitmap_identity_and_every_byte` rejects source release/primary retirement before scrub. `mapping_pins_deny_release_and_aliases_until_exact_retirement` rejects the second alias and pinned release before preparation; the real ownership probe preserves poisoned bytes and existing mappings after alias denial. Imported mappings use the separate explicit policy above. |
| Pinned release preserves allocation state and bytes. | [x] User mapping pins and all outstanding buffer uses block release before the scrub callback. Byte/bitmap tests and `FRAME_BUFFER_USE_READY` cover multiple leases, exclusive pins, wrong-peer retirement, re-leasing, capacity exhaustion and exact final scrub/reclamation. |
| Refuse active/stale-root construction/teardown; unlink before release. | [x] Ownership/heap probes cover active-root denial and stale-root reuse. `page_table::tests::every_allocation_failure_restores_the_exact_source_and_frame_set` now also checks no still-owned parent points into a released table at every allocation cutoff. Removing clone unlink makes that retained regression fail. |
| TX timeout/malformed completion cannot authorize another buffer/descriptor write. | [x] Production-driver host tests and the [TX ownership tests](TX_QUEUE_OWNERSHIP.md) retain quarantine, malformed/unsolicited/late completion and denied-reuse cases. No DMA reset/release authority is inferred. |
| Validate every RX batch ID, duplicate and backing extent before copy/repost; retain IRQ readiness during draining. | [x] [RX ownership tests](RX_QUEUE_OWNERSHIP.md) and `network_device_under_test` cover invalid prefixes, every duplicate-position pair, malformed extents and IRQ/lost-IRQ readiness. These host fixtures do not establish device isolation. |
| Device isolation (explicit remaining criterion in the roadmap). | [ ] Descriptor validation cannot contain a device that ignores descriptors. No IOMMU enforcement or hostile-device isolation qualification exists; the current profile trusts the device. See [H-IOMMU and hardware dependencies](../ROADMAP.md#stage-8--modern-hardware-smp-and-power-management). |
| SMP retirement (explicit future profile extension in the roadmap). | [ ] [The required acknowledged shootdown protocol](TLB_RETIREMENT.md#required-contract-before-enabling-smp) is specified, but concurrent mutation, delayed/stale acknowledgements and cross-CPU reuse are unimplemented and untested. AP admission stays disabled; the current BSP evidence does not qualify SMP. |

### Current reusable-page reference audit

The [retained audit manifest](evidence/f3-sharing/current-consumer-audit.json)
binds this review to the tested source and hashes every reviewed consumer file.

The October 20 continuation enumerates production `alloc_frame`/`free_frame`,
`allocate_zeroed_frame`, `Grant`, `TableMemory`, managed-page pointer conversions,
`data_frame` consumers and physical aliases across `kernel/src`. The table covers
all current reusable managed-page consumers, including validation-only consumers
omitted from the earlier bounded audit. It is not a whole-kernel unsafe-code
review: boot images, reserved firmware objects, MMIO and permanent DMA storage do
not enter the runtime free bitmap. All physical page/table pointers remain trusted
Ring 0 accesses. A new caller must add its reference/alias retirement proof here;
unused buffer lease/pin APIs do not authorize unreviewed raw accesses. None of
these interfaces makes IRQ masking an SMP lock.

| Consumer / release path | Reference and retirement boundary |
| --- | --- |
| `dma_buffer::PinnedBuffer`, `network_dma::DriverFrames`, `VirtioNet` | One kernel Buffer grant and lifetime pin are retained by the sole coordinator. No Rust page references escape TX; only synchronous bounded raw writes occur between exact queue retirements. Reset sets ready=false before MMIO, requires zero readback, clears the sole descriptor before exact-token retirement and scrubbing. Timeout retains the token/page even after late zero. No IOMMU/ATS is admitted. Host allocator RAM has the same ledger but no device accesses. |
| `memory::{alloc_frame,free_frame}` | Zeroing ends before grant publication. Release checks exact live identity and every mapping/use pin before constructing its scoped scrub borrow; the borrow ends before bitmap reuse. |
| `paging::{create_user_address_space,map_user_page_inner,protect_kernel_page}` | Potentially active/shared entry access uses copied volatile values, not `&'static` table arrays. Rollback retains parent identity/slot values, revokes edges, retires any published supervisor split translations, then releases children. |
| `page_table::{clone_supervisor,release_clone}` / `paging::PhysicalTables` | Volatile raw entry operations tolerate MMU A/D writes without Rust table references. Clone rollback now unlinks each parent edge before releasing its child; only new table allocations are reclaimed. |
| `paging::{user_page,copy_from_user,copy_to_user}` | Whole-range grant/pin validation and byte access share one IRQ-masked BSP scope. Only copied bytes/addresses escape; no user-reference borrow survives return. |
| `paging::{map_shared_user_page,revoke_shared_user_page,destroy_user_address_space}` | Source copy and import validation retain copied values only. The entire transaction holds the BSP IRQ scope. Creator teardown prevalidates its tree and every export before mutation, unlinks borrower leaves before exact-token retirement, then permits source retirement/scrub. Borrower teardown retires imports without touching source bytes/alias permissions. |
| `paging::{unmap_heap_page,destroy_user_address_space,release_user_table}` | Inactive-root admission and complete owner-tree validation precede mutation. Private inactive tree scans use copied raw loads only after root/translation retirement excludes hardware writers; shared supervisor access stays volatile. Raw entry values are copied before unlink/free. Supervisor aliases regain write authority only after user retirement; pin retirement precedes scrub. |
| `userspace::{load_elf,build_process_from_plan,reclaim_process}` | ELF copy completes before mapping publication. Failed ELF/stack mapping releases only its unpublished leaf; partial construction destroys the inactive tree. Reclaim switches to the kernel root before destruction. Stored `data_frame` addresses are compared for isolation, not dereferenced. |
| `xstate_probe::observed` and `stream_probe` validation fixtures | The xstate whole-page slice is consumed by the checksum call and dies before unconditional process reclamation; stream fixture raw byte accesses use live owned process data and complete before reclaim. These modules compile only in validation images. No borrowed page slice is stored in process state. |
| `memory` / `paging` validation probes | Deliberate free-page reads occur only while IF is clear, before another allocation; stale tokens deliberately reach denial paths. Simulated pins publish no device DMA. These test-only raw reads do not license production free-page access. |

The entry tests cover all 512 entries, neighbor preservation, sequential
external A/D changes, independent inactive copies and index rejection before pointer access. They do not prove
CPU TLB or DMA behavior. The exact VM ownership/translation/rollback markers
remain required by `cargo xtask test-memory`; no new marker replaces them.

Compatibility is unchanged: no ABI, storage or image migration. Rollback must
revert the paging entry adapter, pure entry helpers and their tests together.
The broader remaining rows above keep F3.2 unchecked. The [new consumer audit](evidence/f3-device/result.json) extends the historical audit with the dynamic TX wrapper, adapter, queue-tail extent and terminal-reset boundary.

## Network queue retirement and teardown preflight (guest runs pending)

The network coordinator pins six zeroed grants as one exclusive use before
advertising either queue. Each binding identifies the leader slot and page
position. Exact token, generation, peer and every grant must match before
retirement. No raw Rust page reference survives a copy. Unpublished allocation
or pin failures return all six or fewer pages. After exposure, only acknowledged
terminal reset permits descriptor unlink, group retirement and scrub. A timeout
retains the group even after late zero. The separate TX pin retires first.
The H-VM probe checks the seven-frame delta and baseline across both lifetimes.
The power harness requires both retirement records before network stop.

Private address-space destruction now tracks table identities, including the
root, within the 64-charge bound. Duplicate edges and mismatched import counts
fail before revocation. The memory probe constructs two edges to an empty
table with a balancing unreachable grant to exercise this distinction.

The 64-charge peer limit now includes each borrowed buffer page. One CPU lease
or ordinary pin costs one charge. A queue group costs six. The network driver
uses the same peer for its group and TX page. Physical ownership stays with
the kernel. A process root cannot retire with outstanding buffer uses.
