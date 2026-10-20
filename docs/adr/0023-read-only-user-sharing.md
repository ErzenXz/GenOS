# ADR-0023: Bounded read-only user mappings

- **Status:** Accepted for the single-BSP kernel mapping API
- **Date:** 2026-10-20
- **Decision owners:** Memory/address-space maintainers
- **Related roadmap gate:** F3.1, F3.2 (partial)
- **Supersedes:** None
- **Superseded by:** None

## Context and decision

Private user grants have one owner and one primary mapping. Cooperating processes
need explicit sharing without granting a borrower authority to free a creator's
allocation or letting creator exit expose reused bytes through a surviving alias.

Permit only read-only, non-executable imports between distinct, exact live user
roots. Both roots must be inactive under the existing IRQ-masked BSP mutation
scope. Deny writable/executable sources, self-sharing and re-export of imports.
The source supervisor alias stays read-only until every import has retired.
This is a kernel API; no new userspace syscall or transferable handle is added.

Four global sealed tokens bind allocation, borrower root, VA and independent
nonwrapping generation. They pin the source allocation and borrower root. Each
import charges the borrower's existing 64-entry quota, including when its page
tables are constructed; physical ownership stays with the creator. The original
allocation grant remains necessary for release. The generation clock and fixed
capacity fail before publication, preserving existing state and bytes.

## Retirement and failed construction

Reserve the token before constructing borrower tables. Every allocation failure
unlinks new edges in reverse order, releases only new tables and cancels the exact
unpublished reservation. Existing mappings survive occupied-VA failures.

Explicit creator revocation validates both roots and the exact imported PTE,
unlinks it, then retires the token. Borrower destruction retires imported leaves
without freeing or changing source bytes. Creator destruction prevalidates its
complete private tree and every export, then revokes all borrower PTEs/tokens
before removing its own primary mapping, restoring its supervisor writable alias,
scrubbing and freeing. An active borrower rejects destruction before mutation.
Normal process reclamation has switched to the kernel root before this destructor.
Empty borrower tables remain charged until ordinary borrower destruction.

CR3 switch-away with PCID/global retention disabled supplies translation retirement
on the admitted BSP. No AP is admitted. An IRQ mask supplies neither SMP nor device
retirement. Kernel raw-pointer/reference use remains a trusted unsafe obligation.

## Alternatives, costs and compatibility

Implicit aliases would omit peer/root authority and make source exit unsafe.
Writable or executable sharing needs additional alias and application protocols;
re-export introduces a revocation graph. An unbounded mapping table introduces
recursive allocation and unbounded teardown. Four direct imports give bounded
revocation and retain the current allocation metadata budgets.

Packing the three frame kinds into the low bits of an aligned mapping binding
reduces each ledger record from 40 to 32 bytes. Host size evidence measures the
ledger at 262832 bytes and combined allocator metadata at 526608, beneath the
unchanged 328000/592000-byte regression budgets. Live-frame and region limits do
not change. No worst-case IRQ latency qualification is claimed.

No application ABI, image layout or storage migration. Rollback must revert the
ledger, paging/allocator adapter, sharing probe and required/forbidden marker
contracts together. No deployed application depends on a sharing syscall.
Dynamic-device adoption, real quiescence, raw-reference audit, IOMMU isolation and
SMP remain separate open F3 criteria.

## Verification

Five `frame_grant::tests::imported_*` tests cover foreign/stale/kind/root identity,
source/root pins, exact replay denial, capacity/generation/quota exhaustion,
cleanup/reuse and bitmap/all-byte preservation before scrub. The unchanged
metadata budgets remain enforced; the pinned Miri suite now expects all 20 grant
tests.

`paging::run_shared_mapping_probe` uses real pages and page tables, all three
allocation failure cutoffs, quota failure after two new tables, occupied-VA
rollback, global exhaustion, active-root/foreign/self/re-export/stale denial,
explicit revocation, both destruction orders and exact reclamation. CPU reads
exercise the imported VA and a replacement mapping after CR3 retirement. RO/NX
admission and copy-out denial are checked; this probe does not execute Ring 3
write/execute faults against shared leaves. The harness requires its unique,
ordered exact result and normal images forbid it. Exact clean-source execution
results are retained separately in the F3 criterion checklist.
