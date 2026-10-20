# Native capability-explicit spawn (C1)

The complete-request path is additive ABI 19 call 63, optional feature
`USER_FEATURE_SPAWN_EXPLICIT` (16). The implementation connects the existing
`native_spawn::Context` admission/transaction to the running process manager,
its persistent stream pool, physical mapper and terminal cleanup. The older
call-55 stored-program adapter remains available with its original convention.
Qualification of the new path is pending the committed-source gates below.

## Request and startup contract

Call 51 must admit feature 16 before use. Call 63 takes `(lifecycle_handle,
request_address, 752, 0, 0, 0)` and returns a typed process handle or an existing
ABI error. The exact caller-owned lifecycle capability authorizes creation;
executable and READ directory authority are separately required. All 752 input
bytes are copied before deferral. No inner user pointer is accepted. Unsupported
record version returns `USER_ERROR_UNSUPPORTED_VERSION`; malformed shape,
strings, authority or budget returns `USER_ERROR_INVALID_ARGUMENT`. Resource
exhaustion or private construction/copy failure returns `USER_ERROR_UNAVAILABLE`.

`genos_abi::native_spawn::UserSpawnRequest` version 1 uses little-endian u64
fields followed by fixed arrays. `encode`/`decode` avoid Rust padding/aliasing
assumptions. The runtime exposes `spawn_explicit` and `spawn_startup`.

| Offset | Meaning |
| --- | --- |
| 0 | Version (1) |
| 8, 16 | Executable and working-directory handles |
| 24, 32, 40 | Stdin reader, stdout writer, stderr writer |
| 48, 56, 64 | Initial mapped-leaf-page, handle and startup-payload budgets |
| 72, 80, 88 | Argument count, environment count, environment-present (0/1) |
| 96, 104 | Used payload length and reserved zero |
| 112–239 | Sixteen exclusive string ends, arguments first then environment |
| 240–751 | At most 512 owned payload bytes, including one NUL per string |

There are at most eight arguments and eight environment entries. Strings may be
empty or contain spaces/non-UTF-8 bytes; embedded NUL is rejected. Environment
keys start with an ASCII letter/underscore, followed by letters/underscore/digits,
then `=` and an arbitrary non-NUL value. Empty values and duplicate keys preserve
caller order. Absent and explicitly empty environments are distinct. Counts,
offsets, terminators and zero unused tails must be canonical; no truncation occurs.

The child enters with RDI=1, RSI pointing to its owned 752-byte startup record,
RDX=752 and RSP eight bytes below that 16-byte-aligned record (RSP mod 16 = 8).
The record lives above the initial stack pointer until exit. It is the admitted
request with executable/directory fields zeroed: neither handle is granted.
Stdio retains its exact opaque identifiers. `_start` must not return.

The trusted resolver reads the exact immutable ELF and supported ABI/layout
from the caller's admitted [stored executable object](STORED_PROGRAMS.md), never
from a declaration in the request. The directory must be a READ File object of
directory kind. Its canonical path becomes both the child's root and cwd;
absolute/relative traversal cannot escape that root. This remains the existing
bounded path identity model, without inode identity across removal/recreation,
symlinks or mutable-storage executable loading.

The child registry starts with exactly the three moved streams. No console,
lifecycle, executable, file, socket or endpoint handle is inherited. Explicit
children also reject legacy ambient console output, direct network exchanges,
socket creation and global endpoint/executable discovery. Ordinary scoped file
opening and bounded stream/heap operations remain available. This is not a
sandbox/resource-policy qualification beyond the initial spawn contract.

Stdin must be a live reader and stdout/stderr distinct live writers, owned by the
exact caller incarnation and authoritative registry, with use right 1 and no
pending wait. Aliasing, null stdio and duplication are unsupported. Stream moves
preserve queued bytes, revoke the donor and use the persistent pool's monotonic,
non-wrapping handle/wait sequences across process-slot reuse.

The mapped-page budget covers the complete initial image plus four stack leaves,
with a ceiling of thirteen leaves (eight RX, one RW, four stack). The initial
handle budget covers three grants and fits the twenty-entry registry. Startup
budget covers used string bytes, at most 512. These are construction budgets;
future charges, CPU time and heap growth are not constrained by this request.
Page-table/owner accounting retains the mapper's existing 64-frame owner quota;
the fixed 752-byte startup layout fits already charged stack pages. Existing
stream limits remain eight 32-byte streams and four owned ends per process.

## Publication, rollback and lifecycle

The exact owned request ID, parent slot/incarnation/task/PID and all request
bytes must still match at deferred completion. No task grant or free process
slot means no child. The manager reserves its parent process handle before
construction; any later failure revokes that reservation. Every authority,
version, string, image, budget and stdio check completes before physical building.

`PrivateProcess` owns every constructed frame until startup copy succeeds.
`Context::construct` moves stdio only after construction; an unpublished bundle
restores the donor on drop. The manager consumes the complete bundle and stores
the runnable slot with no intervening fallible operation. Exit, fault, kill and
supervisor cleanup use `ManagedProcess::revoke_resources`, closing the child's
ends in the same persistent pool before registry clearing and frame reclamation.
Peers drain buffered output to EOF or receive broken-input-peer errors.

The independently exported HEAD/WC/HEX programs accept both startup conventions.
Their explicit entry accepts a scoped path argument or stdin and uses stdout/
stderr streams with partial writes/readiness. Their old shell launches keep the
call-55 behavior. Shell pipelines remain a separate C3 item.

## Acceptance checklist and evidence

Each row maps one criterion, including the former Partial-note integration work,
to permanent retained test inputs. VM run manifests and hashes are required in
addition to these source pointers before this item is checked in the roadmap.

| Criterion | Retained local evidence |
| --- | --- |
| [ ] Application syscall/runtime and startup delivery | `abi::native_spawn` roundtrip/malformed/count/offset/tail tests; `syscall::explicit_spawn_requires_complete_fixed_shape`; runtime `startup_decoding_rejects_partial_and_parent_authority`; `spawn_runtime_probe.S` executes calls 51/63 and validates exact binary/empty/spaced args and duplicate/empty/binary environment in the child's private stack after caller memory is overwritten before completion. |
| [x] Executable reference and trusted declarations | `native_spawn::invalid_elf_abi_and_authority_reject_before_backend_construction`, stored-program envelope/whole-container tests; running adapter uses `Handles::get` and production ELF admission; runtime probe denies forged executable before a zero-allocation builder. |
| [x] Arguments and optional environment admitted without truncation | Eleven `native_spawn::tests` include maximum counts, 512-byte boundaries, absent/empty environment, owned source mutation and invalid env/NUL/count rejection; new wire tests retain canonical serialisation bounds. |
| [x] Working-directory authority defined | Coordinator exact-scope/authority tests; manager resolver requires READ directory kind; runtime probe rejects regular-file and forged cwd and checks confined child scope; Ring 3 open outside root is denied. |
| [x] Stdin/stdout/stderr exclusive atomic admission | Coordinator stale/foreign/wrong-kind/rights/busy/duplicate matrices and closed/reused identifiers; stream atomic move/rollback tests; Ring 3 probe reads prequeued stdin, writes independent exact stdout/stderr and verifies donor revocation. |
| [x] Initial resource budget defined | Coordinator string/budget/ceiling tests; new runtime probe denies insufficient mapped pages/handles/startup payload before physical allocation. Continuing charges remain outside this initial contract. |
| [ ] Whole-request validation and private physical construction | `native_spawn_probe` retains all ten allocation cutoffs, startup-copy failure, unpublished rollback and 32 published-close cycles. New `spawn_runtime_probe` adds exact deferred identity/replay denial, all ten allocation cutoffs in the real manager, late startup failure, no-task/slot/process-handle/registry exhaustion and canceled-parent completion. |
| [ ] Scheduler publication, persistent pool and lifecycle | New real Ring 3 parent/child fixture covers exit, UD2 fault, kill and parent death with exact frame/active-process baselines, donor denial, buffered EOF and broken peer. Existing stream and supervision probes cover parked wait/cancellation and pool slot reuse. |
| [ ] Independently built storage utility integration | HEAD/WC/HEX use runtime startup decoding and explicit stream I/O; committed memory gate must retain real stored-program explicit launches and exact results. |

The historical private component's physical evidence is retained in
`/private/tmp/genos-c1-spawn-evidence-g1009y5x/`; clean `702c53e` passed its memory
gate. Its timing/disk failures were superseded by the clean merged-source full
suite on `7126668`, recorded in [the merged audit](VERIFICATION.md#october-19-acadae-merged-acceptance-and-roadmap-audit).
Those historical results do not qualify the new interface.

## Current close-out verification

Pending committed-source `cargo xtask test-memory`, full `cargo xtask test`,
format/Clippy/dependency/link checks and retained manifests. Required new unique,
ordered memory-only proofs are `NATIVE_SPAWN_RUNTIME_READY` and
`NATIVE_SPAWN_RUNTIME_ROLLBACK`; the evidence parser rejects missing, duplicated,
forged or reordered results, and normal images reject these probe markers.
No pre-existing timeout, resource budget or proof is relaxed.

Rollback uses a matched previous kernel/runtime/SDK/program image. Feature 16
and call 63 are additive; older kernels deterministically reject feature
negotiation. Persistent storage format is unchanged. No live startup/handle or
process migration, remote CI, mutable-file execution, general shell pipeline or
continuing resource-budget claim follows from this criterion.
