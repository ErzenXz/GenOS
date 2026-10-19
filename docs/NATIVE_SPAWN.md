# Native spawn coordinator (C1 partial)

`kernel/src/native_spawn.rs` implements bounded, capability-explicit admission
and an unpublished construction transaction. It uses the production
`native_image::Plan`, unified `HandleTable` and bounded `StreamPool`. This is a
kernel library component; the running process manager and ABI 19 do not call it.
C1 remains unchecked. There is no new syscall or application startup layout.

A request names an executable handle, up to eight argument byte strings, an
optional environment of up to eight `KEY=VALUE` byte strings, a working-directory
handle, three stream endpoints and a budget. Arguments can be empty or contain
spaces and non-UTF-8 bytes; embedded NUL is rejected. Environment keys use ASCII
letters/underscore followed by letters/underscore/digits. Values may be empty.
Duplicate keys retain caller order; no lookup or substitution occurs here.
Absent and explicitly empty environments remain distinct. The combined payload
including one terminator per string is at most 512 bytes. Admission copies all
argument/environment bytes without truncation; the immutable ELF source remains
borrowed for the child's lifetime.

The trusted kernel resolver must bind the exact immutable ELF and declared
ABI/image-layout versions to a live Executable handle with EXECUTE right 1.
A request cannot supply those declarations as evidence. Unsupported declarations
are rejected before ELF construction. This is not authentication or inspection
of an embedded ABI note: the existing ELF format has no such note. The resolver
must also verify that the supplied READ File handle denotes a directory and
bind it to a confined `DirectoryScope`. Paths alone confer no authority. No
parent directory scope, console, lifecycle, file, socket, endpoint or executable
handle is installed in the child's registry. Its only registry entries are the
three explicitly moved streams; directory authority is the explicit scope.
The component cannot prevent a future backend from adding ambient authority;
that adapter must preserve this contract when integrated.

Stdin must be a live reader; stdout and stderr must be distinct live writers.
All three must belong to the exact parent incarnation and registry, carry use
right 1 and have no pending wait. Handles move exclusively, preserving identifiers
and queued bytes. The parent loses access on publication. Duplication, aliased
stdout/stderr and null stdio are not implemented. Stream identifiers and waits
retain their existing monotonic non-wrapping policy. The caller serializes the
pool and registries, uses fresh immutable child incarnation keys, and retains
the pool across process reuse. Admission rejects zero identities, the parent
identity and child identities already owning endpoints in this pool.

The request's page budget must cover the complete image and four stack leaf
pages; its handle budget must cover three stream handles and fit the child's
registry. Page/handle/startup budgets must each fit the caller's kernel ceiling,
and startup bytes must fit the fixed buffer. This admits a bounded initial
image, **not** heap growth, page-table frame accounting, CPU time or future
resource charges. The paging adapter must enforce its own owner/frame quotas.

## Construction and rollback

All authority, version, ELF/layout, string, budget and stream checks finish
before the backend builder runs. The coordinator creates no physical frames or
process slots. The backend receives the immutable admitted plan and a private
resource guard supplied by the caller. Every intermediate allocation must be
owned by that guard and reclaimed by its Drop implementation, including when
construction returns an error. The builder must not publish runnable state or
modify capability ownership. After successful building, all streams move in a
single atomic batch. There is no allocation or recoverable failure in that batch
commit after its preflight.

| Boundary | Result and cleanup |
| --- | --- |
| Invalid handle/type/rights/owner, version, ELF/layout, string or budget | Builder is not called; guard drops; streams, bytes and parent registry are unchanged. |
| Backend construction error | Guard drops with all partial reservations; no streams moved and no child published. |
| Dropped unpublished `PendingChild` | Reserved parent registry slots and exclusive pool borrow permit an infallible reverse move; parent stream authority/bytes are restored before the backend guard drops. |
| Explicit `PendingChild::publish` | Transfers the complete private bundle to the process manager. Only then may the manager make it runnable. |
| Published child terminal path | The manager must call `Child::close` with the same pool; it closes owned streams before dropping backend resources. Peers drain buffered output to EOF or observe broken input peer. |

A published `Child` deliberately does not own a mutable pool borrow, allowing a
future manager to retain multiple children. Its `close` obligation is explicit:
ordinary Drop of a published bundle does not close its pool entries. A future
process-manager adapter must wire exit, fault, kill and publication failure to
that method before claiming lifecycle integration. No scheduler liveness or
hardware reclamation claim follows from this component.

## Retained local tests and remaining work

`cargo test --offline -p kernel --lib native_spawn::tests` runs nine tests covering
exact grants and explicit confinement; owned startup bytes; invalid/late-invalid
ELF and unsupported ABI/layout; stale, forged, wrong-kind, wrong-rights and
wrong-owner authority; closed/reused stream handles; busy waits and duplicate
stdio; every private backend reservation cutoff; unpublished-drop rollback;
string/count/capacity bounds and each kernel ceiling; and successful stream
cleanup with exact output, EOF and broken-peer observations. The backend cutoff
fixture counts private reservations; it does not allocate or reclaim physical
frames. `cargo test --offline -p kernel --lib stream::tests` additionally checks
the actual stream batch move, full/colliding destination rollback, byte retention
and old wait-token denial.

Remaining: trusted executable/directory registration in the running manager;
a versioned copy-in syscall and runtime startup record; physical construction
adapter with exact slot/frame/handle-budget fault injection; scheduler publication
and cancellation; process-wide lifecycle hooks; storage executable loading;
Ring 3 negative/exhaustion/cleanup proofs; and integration of the independently built
[storage utilities](STORED_PROGRAMS.md) with this coordinator's explicit stream
contract. Those utilities now use a bounded adapter to the running manager.
Existing fixed init/shell launches retain their documented
behavior and do not acquire this coordinator's contract. Rollback removes this
internal component and its handle kind; no public ABI or disk-format migration
is required.
