# Native capability-explicit spawn (C1)

The complete-request path is additive ABI 19 call 63, optional feature
`USER_FEATURE_SPAWN_EXPLICIT` (16). The implementation connects the existing
`native_spawn::Context` admission/transaction to the running process manager,
its persistent stream pool, physical mapper and terminal cleanup. The older
call-55 stored-program adapter remains available with its original convention.
**Implemented, local evidence:** the complete `cargo xtask test` passes on clean
`8394c96`; the [close-out record](#october-20-close-out) retains the exact source,
profile, manifests and proof pointers. No remote CI result is claimed.
The separate [C3 pipeline adapter](PIPELINES.md) uses feature 32 and call 64
for atomic two-end startup on the narrower stored-program path. It does not
replace this complete request. The retained full-suite run above predates the
combined merge; it does not qualify the merged source or pipeline ABI reassignment.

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
socket creation and global endpoint/executable discovery. The ScopedReader
profile uses a default-deny syscall allowlist and permits only READ file opens
inside the granted directory. WRITE/MANAGE escalation and file-tool mutations
are denied. Stream/heap operations remain subject to continuing handle/page
ceilings. This bounded profile does not establish user authentication, general
delegation or hostile-workload qualification; see [SEC1/SEC2](SECURITY.md#sec1sec2-acceptance-checklist-and-evidence-map).

Stdin must be a live reader and stdout/stderr distinct live writers, owned by the
exact caller incarnation and authoritative registry, with use right 1 and no
pending wait. Aliasing, null stdio and duplication are unsupported. Stream moves
preserve queued bytes, revoke the donor and use the persistent pool's monotonic,
non-wrapping handle/wait sequences across process-slot reuse.

The mapped-page budget covers the complete initial image plus four stack leaves,
with a ceiling of thirteen leaves (eight RX, one RW, four stack). The initial
handle budget covers three grants and fits the twenty-entry registry. Startup
budget covers used string bytes, at most 512. The handle ceiling persists after publication, close and registry clear.
Image/stack leaves are deducted from the page budget; heap growth uses only
the remaining leaves, restored by unmap. New grants/mappings fail before
publication/allocation when their ceilings are exhausted. CPU time and
persistent-storage/network quotas are not constrained by this request.
Page-table/owner accounting retains the mapper's existing 64-frame owner quota;
the fixed 752-byte startup layout fits already charged stack pages. Existing
stream limits remain eight 32-byte streams and four owned ends per process.

## Publication, rollback and lifecycle

The exact request ID, parent slot/incarnation/task/PID, image, mode and request
kind must still match at deferred completion. Outboxes carry only this bounded
identity; the complete immutable request bytes remain in the manager's pending
state and cannot be substituted by a completion. No task grant or free process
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
call-55 behavior. Active shell pipelines use the separate C3 adapter.

## Acceptance checklist and evidence

Each row maps one criterion, including the former Partial-note integration work,
to permanent retained test inputs. The committed-source VM manifests and hashes
in the close-out record below qualify all rows for the documented reference profile.

| Criterion | Retained local evidence |
| --- | --- |
| [x] Application syscall/runtime and startup delivery | `abi::native_spawn` roundtrip/malformed/count/offset/tail tests; `syscall::explicit_spawn_requires_complete_fixed_shape`; runtime `startup_decoding_rejects_partial_and_parent_authority`; `spawn_runtime_probe.S` executes calls 51/63 and validates exact binary/empty/spaced args and duplicate/empty/binary environment in the child's private stack after caller memory is overwritten before completion. |
| [x] Executable reference and trusted declarations | `native_spawn::invalid_elf_abi_and_authority_reject_before_backend_construction`, stored-program envelope/whole-container tests; running adapter uses `Handles::get` and production ELF admission; runtime probe denies forged executable before a zero-allocation builder. |
| [x] Arguments and optional environment admitted without truncation | Eleven `native_spawn::tests` include maximum counts, 512-byte boundaries, absent/empty environment, owned source mutation and invalid env/NUL/count rejection; new wire tests retain canonical serialisation bounds. |
| [x] Working-directory authority defined | Coordinator exact-scope/authority tests; manager resolver requires READ directory kind; runtime probe rejects regular-file and forged cwd and checks confined child scope; Ring 3 open outside root is denied. |
| [x] Stdin/stdout/stderr exclusive atomic admission | Coordinator stale/foreign/wrong-kind/rights/busy/duplicate matrices and closed/reused identifiers; stream atomic move/rollback tests; Ring 3 probe reads prequeued stdin, writes independent exact stdout/stderr and verifies donor revocation. |
| [x] Initial resource budget defined | Coordinator string/budget/ceiling tests; runtime probe denies insufficient mapped pages/handles/startup payload before physical allocation. The SEC1/SEC2 follow-up retains continuing handle/page charges and tests close/unmap reuse; wider resource qualification remains open. |
| [x] Whole-request validation and private physical construction | `native_spawn_probe` retains all ten allocation cutoffs, startup-copy failure, unpublished rollback and 32 published-close cycles. `spawn_runtime_probe` adds exact deferred identity/replay denial, all ten allocation cutoffs in the real manager, late startup failure, no-task/slot/process-handle/registry exhaustion and canceled-parent completion. |
| [x] Scheduler publication, persistent pool and lifecycle | Real Ring 3 parent/child fixture covers exit, UD2 fault, kill and parent death with exact frame/active-process baselines, donor denial, buffered EOF and broken peer. Existing stream and supervision probes cover parked wait/cancellation and pool slot reuse. |
| [x] Independently built storage utility integration | HEAD/WC/HEX use runtime startup decoding and explicit stream I/O; `NATIVE_SPAWN_UTILITIES_READY` in the committed memory gate retains each program with stdin and a scoped file path, forced partial stdout/readiness and exact cleanup. |

The historical private component's physical evidence is retained in
`/private/tmp/genos-c1-spawn-evidence-g1009y5x/`; clean `702c53e` passed its memory
gate. Its timing/disk failures were superseded by the clean merged-source full
suite on `7126668`, recorded in [the merged audit](VERIFICATION.md#october-19-acadae-merged-acceptance-and-roadmap-audit).
Those historical results do not qualify the new interface.

## October 20 close-out

The tested software source is clean commit
`8394c96` (full identity in every manifest). The command
`CARGO_INCREMENTAL=0 cargo xtask test` passed with the matching
`genos-q35-tcg-v4` environment. It includes all host suites, storage/network
variants, the independent SDK, physical memory gate, all 52 exact-address CPU
protection probes across four feature profiles, normal debug/release/recovery,
session failure/recovery, scripting and the final console workflow.
The later checklist commit changed documentation only. This historical run
predates the C3 merge and does not establish merged-source qualification.

Retained local archive: `/private/tmp/genos-c1-spawn-closeout-uvxyped6/`.
`verification-results.json` indexes **97 passing current-source manifests**;
`SHA256-index.json` hashes **457 retained files**. The archive retains earlier
failed attempts separately as historical evidence. All paths below are relative
to that archive. Generated images, exported SDK builds and compiler output are
disposable; the persistent `build/genos-data.img` is preserved.

| Check | Retained evidence |
| --- | --- |
| Complete committed-source suite | `commands/c1-spawn-full-fourth.log` (exit 0), source `8394c96`, clean tree and matching profile in the indexed manifests. |
| Complete request, physical rollback, publication, budgets, lifecycle and utilities | `build/validation-evidence/1792457718260081000/serial-memory/{manifest.txt,serial.log}`; all five exact `NATIVE_SPAWN_*` proofs, ten physical cutoffs, 32 private-component close cycles, four actual child terminal scenarios and six real utility launches. |
| Required runtime proof | `NATIVE_SPAWN_RUNTIME_READY ring3=true startup=owned stdio=exclusive terminal=exit,fault,kill,parent reclaimed=true`. |
| Required manager rollback proof | `NATIVE_SPAWN_RUNTIME_ROLLBACK allocation_points=10 startup=denied slots=denied handles=denied canceled=denied frames_unchanged=true`. |
| Required independently built utility proof | `NATIVE_SPAWN_UTILITIES_READY images=3 stdin=true paths=scoped stdout=partial waits=true reclaimed=true`; `utility-artifacts.json` retains ELF hashes and RX sizes HEAD=3832, WC=4064, HEX=3832 bytes, each below the unchanged 4096-byte limit. |
| Existing call-55 compatibility and real shell commands | `build/normal-evidence/1792458087669580000/normal-debug/` and `1792458169218720000/release/` retain exact outputs and cleanup. |
| Targeted network gate and unchanged stack reserve | `commands/c1-spawn-network.log`; `build/validation-evidence/1792457320082317000/network/` and `1792457353138757000/network-without-http/`. Network privilege-stack remaining=6704 exceeds the unchanged 4096-byte minimum; memory remaining=24064. |
| Formatting, strict Clippy for ABI/runtime/xtask/kernel library and full memory-feature kernel, runtime unit tests, dependency directions and Markdown links | `commands/c1-spawn-quality.log`, all exit 0. Runtime startup decoder tests pass in addition to the full-suite host tests. |

The evidence parser requires unique ordered memory-only results and rejects
omitted, duplicated, forged and reordered proofs. Normal-image checks reject
these probe markers. The physical probe and deep runtime fixtures run only in
memory-validation images; they add no construction churn to ordinary boots.

Earlier attempts exposed and fixed a deliberate wrong-rights fixture's baseline
assertion, a newly assigned feature bit in an existing negative test, and real
privilege-stack pressure from forwarding the complete startup payload. The fix
keeps bytes in pending manager state, enforces a compact outbox at compile time,
and isolates copy-in from the common syscall frame. The failed stack run on
`a81e611` retained only 3776 reserve bytes; the successful corrected-source
network run retains 6704. One unchanged-source host-child timing test missed its
existing two-second deadline, then passed alone and in the complete retry.
No test, timeout, stack reserve, linker limit or resource budget was relaxed.

The repository-wide lexical unsafe inventory was already stale at the starting
source; unrelated entries were not refreshed. `commands/c1-spawn-unsafe-review.txt`
retains the scoped comparison against `c28a542`. New boundaries are the linked
immutable fixture slice/assembly, synchronous runtime wire copy and owned-stack
startup decoding. The manager construction adapter adds no unsafe memory access.
This scoped source review is not whole-kernel unsafe qualification.

Every criterion in this C1 item now has retained local evidence. No unavailable
hardware, reviewer or wall-clock dependency remains for this bounded contract.

Rollback uses a matched previous kernel/runtime/SDK/program image. Feature 16
and call 63 are additive; older kernels deterministically reject feature
negotiation. Persistent storage format is unchanged. No live startup/handle or
process migration, remote CI, mutable-file execution, general job-control or
continuing resource-budget claim follows from this criterion.
