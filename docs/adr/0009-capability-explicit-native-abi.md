# ADR-0009: Keep the native ABI capability-explicit and versioned

- **Status:** Proposed; records the implemented ABI 19 direction, not a stable SDK promise.
- **Date:** 2026-09-23
- **Decision owners:** userspace/runtime maintainers
- **Related roadmap:** F4.5, C1, F7.3
- **Supersedes:** None

## Decision

GenOS runs separately linked static x86_64 ELF applications at Ring 3. The
kernel and userspace runtime share `genos_abi` layouts and numbers, currently
ABI 19 and image layout 2. Applications enter through the bounded `int 0x80`
interface. A process receives explicit typed console, file, namespace,
lifecycle, endpoint and socket handles rather than authority from a path,
PID or raw address alone. The kernel validates each user range and handle
kind/rights/owner before publishing a request; copied request bytes outlive
the caller's temporary buffer. Completion rechecks request and process
incarnation. Close, normal exit, fault and kill revoke remaining authority.

The current image window has one RW ABI data page, at most eight RX executable
pages, four stack pages and an unmapped stack guard. `SHELL.ELF` compiles with
a size-oriented package profile to remain within that **unchanged** window;
the build must link, not merely pass Clippy. The 80-byte console text bound,
128-byte file/socket transfer units and typed structures are part of this
experimental ABI. The bounded editor does not turn the console handle into
general stdin/stdout streams.

ABI 19 adds per-process directory scope: a kernel-owned immutable root and cwd.
Changing cwd requires a live READ directory capability; it cannot install an
arbitrary path. File traversal is resolved and checked beneath the scope in the
kernel/VFS, including relative paths and rejection of `..` above the root.
Children inherit the scope and a replacement shell starts fresh at `/`. The
scope stores bounded paths; directory inode identity across removal/recreation,
symlinks and rename are not provided. Rebuild kernel/runtime/apps together when
rolling back this ABI change.

## Why this trade-off

A POSIX-like ambient namespace and `fork` would be familiar, but would add
inheritance, copy-on-write, descriptor and cancellation semantics before
GenOS can account for its current handles and frames. The selected explicit
interface makes a small static application possible now and exposes denial
and cleanup as testable operations. It also limits application breadth:
general named spawn, argument/environment passing, streams and
service supervision remain C1 work, not hidden semantics of `run init`.

## Failure and compatibility

Wrong-kind/stale/forged handles, invalid buffers, unsupported ELF layouts,
full tables and exhausted frame quotas fail without a runnable child or
partial capability. A request canceled after admission must not apply a stale
completion to a reused process slot. ABI additions that change a structure's
meaning or size require a versioned record or feature negotiation; adding
key codes 8–13 to the existing fixed event layout is a compatible extension.
The package version alone does not negotiate ABI compatibility.

The downgrade path is a matched old kernel, runtime, applications and data
image, not an old app mixed with an arbitrary new kernel. Stop sessions,
close/revoke handles, retain both complete bundles, and test unsupported
version errors before activation. A running process, socket or console line
does not migrate across reboot. The [compatibility inventory](../COMPATIBILITY.md)
records each public ABI/storage boundary and its rollback limits.

## Evidence and limits

`cargo test -p genos_abi`, `cargo test -p genos-shell --lib`,
`cargo xtask test-sdk`, the clean full suite and the ten-case
[serial editing proof](../../tools/test_terminal_editing.py) exercise actual
layouts, external linking, Ring 3 execution and typed denial/cleanup paths.
The [userspace contract](../USERSPACE.md) and [shared ABI](../../crates/abi/src/lib.rs)
are the implementation references. This ADR does not establish a stable
binary support period, hostile-application security audit, dynamic loader or
general stream/launch contract.

## C1 internal construction slice (2026-10-19)

The [native spawn coordinator](../NATIVE_SPAWN.md) now admits explicit executable,
startup strings, directory, stream and initial-budget inputs before invoking a
private builder. Exclusive stream moves preserve the pool's single-owner policy;
an unpublished guard restores parent authority on abandonment. The declaration
of executable ABI/layout is trusted kernel resolver metadata, not an ELF note or
user assertion. This component changes no public ABI. The running init/shell
manager, physical builder, syscall/startup and lifecycle integration remain open.

## C1 optional owned heap (2026-10-19)

The [owned-heap contract](../USER_HEAP.md) adds calls 51–53 without changing
existing ABI 19 records or image layout 2. Call 51 checks exact versions and
required optional features with a distinct unsupported-version error; callers
must reject an unknown call on older kernels. The bounded anonymous RW/NX arena
uses per-process ownership and the existing frame-owner ceiling. Map rollback,
individual unmap and whole-process teardown preserve frame accounting. This
chooses a simple eager arena over demand paging or allocator semantics.
Rollback remains a complete matched bundle; heap state does not migrate.
Boot/SDK ELF still lacks version metadata for pre-execution ABI rejection.


## C1 storage-program adapter (2026-10-19)

The [stored-program contract](../STORED_PROGRAMS.md) adds optional feature value 2,
calls 54–55 and executable close through call 15 without changing existing ABI
19 records. A versioned APP envelope declares exact ABI/layout/features before
ELF admission. Immutable boot-disk bytes avoid mutable-source races and copying
large binaries into the 512-byte file store. Per-owner executable metadata and
registry rights must both admit launch; parent request identity is rechecked
before private construction and publication. The child owns one copied path
argument and inherits directory scope, with no lifecycle/console-input grant.
Three independent SDK builds exercise this adapter. It deliberately leaves the
coordinator's explicit streams/environment/budgets integration open, as recorded
in C1. Rollback uses a complete matched boot/SDK bundle; no persistent user-data
format changes. Host tests, physical allocation cutoffs and normal shell
transcripts are the local evidence boundaries.

## C1 bounded stream interface (2026-10-19)

The [stream contract and acceptance matrix](../STREAMS.md) add optional feature
value 4 and calls 56–61. One manager-owned fixed pool supplies exclusive typed
ends, copy-atomic partial byte I/O and exact readiness requests without retained
user pointers. Grant/cancel requires existing typed process authority and a live
target incarnation. Creation admits both ends locally; a separate exclusive move
revokes the donor. This keeps byte payloads independent of structured endpoint
messages and avoids ambient PID grants or endpoint duplication. Close and
exit/fault/kill revoke the same pool authority before clearing registries.
Readiness is bounded and cancelable; it does not itself read or write bytes.
The reference-VM fixture and host negative/exhaustion/cleanup tests are linked
from the contract. Spawn startup/stdio and shell pipelines are covered by the later additions below.
Rollback still requires the complete matched bundle and process restart, with
no on-disk change or live stream migration.

## C1 complete-request integration (2026-10-20)

The [native spawn contract](../NATIVE_SPAWN.md) adds feature 16 and call 63,
separate from call 55. A pointer-free versioned request owns all startup bytes
before deferral; manager-owned executable/directory metadata admits authority.
Private paging and a reserved process handle precede the atomic stdio move and
runnable-slot publication. The startup copy zeros ungranted executable/directory
identifiers; existing terminal cleanup closes moved ends in the persistent pool.
Explicit children reject legacy ambient output/network/discovery entry points.
This preserves the bounded immutable-storage profile and initial-only budgets.
Downgrade the complete matched bundle; no persistent format changes. The linked
acceptance checklist retains the exact source, profile and local qualification.

## C3 atomic stream startup (2026-10-19)

The [pipeline contract](../PIPELINES.md) adds optional feature 32 and call 64.
The stored adapter's one owned argument is retained; two explicit stream ends
move together after private construction, startup copying and handle admission,
before runnable publication. This prevents a runnable child racing a later
stdio grant. Deferred request identity includes both endpoints. Failed partial
pipeline startup closes controller ends and kills/reaps already published
children. It does not implement the separate full spawn coordinator's
arguments/environment/stderr/budget record. Existing ABI 19 records and call 55
are unchanged. The existing process/handle/stream and shell image budgets remain
fixed. Rollback uses the complete previous bundle and process restart, without
persistent data migration. The pipeline acceptance matrix owns local evidence.

The C1 and C3 close-out records identify separate pre-merge source runs. The
combined ABI keeps explicit spawn at feature 16/call 63 and assigns pipelines
feature 32/call 64; the earlier pipeline feature 16/call 63 assignment was a
branch-local collision. Those historical suites do not qualify the combined
source or this reassignment. Applications must negotiate their matching feature
with a matched kernel/runtime/SDK bundle.


## C3 bounded native console interruption (2026-10-20)

The [native interruption contract](../JOBS.md#native-foreground-interruption)
adds optional ABI 19 feature 64/call 65 with scalar ARM/TAKE/DISARM operations.
The exact live console capability and unified USE rights authenticate each
operation. One process-owned coalesced latch accepts Ctrl-C independently of an
input wait; resource revocation clears it before process replacement. Native
pipeline cleanup retains existing process-handle authority and stream cancellation.
This avoids depending on the cooperative component's unauthenticated logical
stage IDs, while leaving background groups and mode restoration explicitly open.
Existing layouts/calls and disk formats are unchanged; rollback restarts a matched
bundle, and unsupported feature negotiation rejects older kernels.
