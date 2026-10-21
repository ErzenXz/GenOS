# ADR-0016: Bounded kernel-buffer use grants

- **Status:** Accepted for the bounded kernel-buffer interface
- **Date:** 2026-10-19
- **Decision owners:** Memory/allocator maintainers
- **Related roadmap gate:** F3.1, F3.2 (partial)
- **Supersedes:** None
- **Superseded by:** None

## Context and decision

Allocation grants already bind owner, generation, kind and ledger slot, and user
PTE pins prevent premature release. Neither represents explicit CPU buffer sharing
or temporary device use. Address-based retirement would let an old completion
retire a later use of the same physical page.

Add kernel-owned order-0 `Kind::Buffer` allocations and four global `BufferUse`
records in the production ledger. Distinct peers may hold simultaneous CPU leases;
a device pin excludes every other use of its buffer. Neither changes the allocation
owner. User/table frames cannot acquire these uses; buffers cannot become user
mappings or recover allocation authority through address lookup.

Each private-field token contains the full allocation grant, peer, independent
generation and use kind. Use and allocation identities share the existing
non-wrapping generation clock. Exact token plus matching peer retires one use.
Release checks all uses before physical preparation. Capacity/generation denial,
stale tokens, duplicate retirement and wrong peers preserve allocations, existing
uses and bytes; diagnostic counters may advance. No page allocation occurs during
use admission, and a failed admission publishes no token.

All adapter operations use the existing reentry-checked, IRQ-masked BSP scope.
Retirement is unsafe: callers must first stop every access under the token. Device
retirement additionally requires established hardware quiescence and translation
retirement, not a timeout or software completion alone. The allocation owner must
suspend CPU access during device use; concurrent CPU leases must obey Rust aliasing.
Tokens create no Rust borrows, hardware mappings or DMA descriptors. Kernel code
and raw pointers remain trusted.

## Failure, recovery and alternatives

Token drop, cancellation, process exit, timeout, failed reset and device removal
never automatically unpin. Failed/partial constructors must retire each already
acquired use before releasing the grant. If quiescence cannot be established, keep
the pin and allocation live. Existing permanently claimed VirtIO storage continues
to retain memory after failure; no driver is migrated by this decision.

Keeping all dynamic sharing forbidden would leave no explicit lifetime primitive.
An unbounded reference count would not identify which borrower or stale completion
retired a use. A dynamic use table adds allocator recursion and an additional
failure boundary. Four sealed records provide bounded admission and exact replay
denial while fitting the existing metadata ceilings; expanding that resource
contract requires another explicit decision.

## Costs, compatibility and rollback

The four records add 256 bytes: the production ledger is 327,984 bytes and combined
allocator metadata is 591,760 bytes, within unchanged 328,000/592,000-byte tests.
Release scans at most four use records in addition to its existing identity check.
No worst-case IRQ latency qualification is claimed.

No userspace ABI, boot layout or storage format changes. Existing callers keep
their allocation and mapping behavior. Reverting this change requires reverting
the buffer kind, ledger/adapter interfaces, probe and harness marker together.
Future consumers must be removed or migrated before such a rollback. General user
shared mappings, contiguous DMA, IOMMU protection, hardware reset/removal, raw
reference auditing and SMP remain open.

## Verification

The production pure ledger's host regressions cover multiple CPU peers, duplicate
leases, exclusive pins, wrong/forged/stale identities, same-allocation re-leasing,
physical reuse, global capacity across multiple buffers, generation exhaustion,
failed release preparation, unchanged backing bytes and exact cleanup. The existing
metadata budgets remain enforced. The Miri harness's required test count includes
the new cases; a native pass does not claim an interpreted pass.

`cargo xtask test-memory` requires the ordered exact record:

```
FRAME_BUFFER_USE_READY shared=denied pinned=denied stale=denied exhausted=denied reclaimed=true
```

The BSP probe uses real allocator pages and simulated device ownership. It proves
release denial before scrubbing, byte preservation, use-table exhaustion, stale
retirement/release denial, final scrub, frame reuse and return to baseline. The
harness rejects omitted, duplicate, forged and reordered records; normal kernels
must omit this marker. No hardware performs DMA in this probe. Full suite results
and retained evidence are recorded separately in [VERIFICATION.md](../VERIFICATION.md).

## Current consumer continuation

The [F3 VirtIO TX consumer](../F3_DEVICE_RETIREMENT.md) adopts one device pin
through the queue lifetime. Exact completion controls byte reuse, while only
terminal reset permits allocation-pin retirement and scrub/release. RX/queues
remain permanent. [Read-only user imports](../FRAME_GRANTS.md#read-only-user-sharing-and-revocation) separately close the earlier general-user-sharing remaining criterion for their scoped RO/NX kernel-only API. IOMMU/physical/SMP obligations remain open.
