# Native spawn coordinator (C1 partial)

`kernel/src/native_spawn.rs` implements bounded, capability-explicit admission
and an unpublished construction transaction. It uses the production
`native_image::Plan`, unified `HandleTable` and bounded `StreamPool`. This is a
kernel library component; the running process manager and ABI 19 do not call it.
The separate [C3 pipeline adapter](PIPELINES.md) adds atomic two-end startup to
the narrower stored-program path; it does not implement this complete request.
C1 remains unchecked. There is no new syscall or application startup layout.

The [merged-source full suite](VERIFICATION.md#october-19-acadae-merged-acceptance-and-roadmap-audit)
passes on clean `7126668`, including the real physical rollback probe. This
supersedes the historical branch full-gate blocker below; the complete-request
runtime integration gaps remain open.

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

## Acceptance checklist and evidence

This checklist covers every field and the publication requirement in the Stage 7
C1 spawn item. A checked definition below is scoped to the kernel component; the
application interface and complete-request publication gate remain unchecked.
The existing call 55 is the narrower [stored-program adapter](STORED_PROGRAMS.md),
not this complete request. The implementation gaps require code, not physical
hardware or an independent review. A full-gate rerun also requires a host that
meets the existing VM deadlines; see the local execution record below.

- [ ] **Native capability-explicit spawn available to applications.**
  `Request` and `Context::construct` define the kernel contract. Missing:
  versioned syscall copy-in, runtime API, trusted manager resolution and dispatch.
- [x] **Executable reference defined and admitted.** `Request::executable` is a
  live EXECUTE-right handle bound to immutable ELF by `Context::executable`.
  `invalid_elf_abi_and_authority_reject_before_backend_construction` retains
  invalid/late-invalid ELF, version, forged, wrong-kind and wrong-rights cases.
  The stored adapter independently tests real executable registration; its
  registry has not been connected to this coordinator.
- [x] **Arguments defined without truncation or borrowed startup data.**
  `Strings::copy` owns up to eight byte strings.
  `successful_child_has_exact_grants_owned_startup_and_explicit_scope`,
  `maximum_string_counts_preserve_argument_bytes_and_environment_order`, and
  `string_and_budget_bounds_reject_without_truncation_or_construction` cover
  mutation of the original buffer, empty/binary/spaced arguments, exact limits,
  excess counts/bytes and NUL rejection. Delivery to a native startup record
  remains part of the unchecked application interface.
- [x] **Optional environment defined.** The same maximum-count test preserves
  duplicate keys in order, empty values and binary values;
  `maximum_startup_and_absent_versus_empty_environment_are_preserved` distinguishes
  absent/empty environments at the exact 512-byte limit. String-bound tests
  reject invalid keys, missing equals, NUL and excess counts. Child startup
  delivery remains open.
- [x] **Working-directory authority defined.** `WorkingDirectory` binds a READ
  directory handle to an explicit `DirectoryScope`; successful-child tests
  reject escape and confirm no inherited ambient handles. Authority-negative
  tests reject mismatched/missing/wrong-rights handles. The running resolver
  must still check directory object kind and construct the confined scope.
- [x] **Stdin defined.** The first grant must be a reader. Successful-child tests
  retain queued input and revoke the donor;
  `stale_wrong_owner_kind_rights_duplicate_and_waiting_stdio_are_atomic_denials`
  rejects foreign, wrong-direction and busy grants without a partial move.
- [x] **Stdout defined.** The second grant must be a distinct writer. Success
  checks exact bytes and drained EOF; the same denial matrix rejects aliasing,
  wrong kind/rights and forged handles.
- [x] **Stderr defined.** The third grant must independently pass the writer
  checks. The late invalid-stderr matrix and
  `closed_reused_stream_identifiers_cannot_grant_the_replacement_endpoint` retain
  all-or-nothing transfer and stale-reuse evidence. Stdio startup delivery and
  coordinator stdio integration with stream syscalls and lifecycle hooks remain
  open for all three endpoints.
- [x] **Initial resource budget defined.** `Budget` bounds mapped image/stack
  leaf pages, three initial handles and copied startup bytes against kernel
  ceilings. String/budget tests and
  `kernel_ceiling_and_existing_child_incarnation_are_admission_limits` cover
  insufficient/excessive/overflowing requests, registry exhaustion and reused
  child ownership. This is an initial construction budget; continuing process
  charges and page-table/owner quotas still require the manager adapter.
- [ ] **Validate the whole request before making the child runnable.** Host
  negative matrices prove the builder is never called for rejected requests.
  The physical probe below proves real private construction/rollback, including
  late invalid strings/stdio before any allocation. It never schedules a child.
  Missing: owned syscall copy-in, physical startup delivery, process-slot and
  process-handle publication coordinated with the stdio transaction, cancellation
  and terminal hooks, and Ring 3 positive/negative/exhaustion/cleanup proofs.

## Real paging construction evidence

`userspace::PrivateProcess` now guards the running stored-program adapter
through startup copying and process-handle registration. The shared
`build_process_from_plan` consumes the admitted immutable image plan. A failed
partial build retains the existing mapper rollback; after a successful build,
all later early returns reclaim the private address space through the guard.
Publication takes the process out of the guard immediately before manager
ownership. This is an internal refactor of the existing adapter, not a change
to call 55 or its inherited directory/console behavior.

`kernel/src/native_spawn_probe.rs` uses this same guard and real mapper as the
coordinator backend in memory-validation images. It loads the installed `wc` ELF from
the boot storage container, supplies private trusted executable/directory
metadata and real stream/handle tables, and checks:

- exact error classes for rejected executable, page budget, late environment
  string and late aliased stderr, without invoking the physical builder;
- every physical allocation failure through the first successful construction
  (ten allocation points), with unchanged frame and active-process counts;
- failed startup copy into the guard page after a complete build, and successful
  unpublished-drop rollback, restoring every parent stream and queued input;
- 32 published-bundle/close cycles with exact allocator/process baselines, donor
  revocation, exact stdout/stderr bytes, drained EOF and broken stdin peer.

The probe publishes only a coordinator bundle; it never enters Ring 3, installs
a process slot, grants a task or calls the scheduler. Its temporary private
registries do not prove manager object resolution or a persistent stream pool.

The memory-validation contract requires the exact unique marker
`NATIVE_SPAWN_PHYSICAL_READY cycles=32 rejected=4 restored=true frames_unchanged=true`.
`cargo xtask test-memory` also requires
`NATIVE_SPAWN_PHYSICAL_ROLLBACK allocation_points=10 frames_unchanged=true`
before it. Contract regressions reject omitted, duplicated, forged and reordered
proofs. Production-image checking rejects either probe marker.

## Local execution record

The tested implementation is clean commit
`702c53e83fc4402d3685a49a4f5849b7215df3a6` on the matching
`genos-q35-tcg-v4` environment. The later evidence-only commit changes no
executable source. **The complete `cargo xtask test` has not passed here.**

The retained archive is `/private/tmp/genos-c1-spawn-evidence-g1009y5x/`.
Paths below are relative to that archive, which preserves the harness's original
`build/` layout. `SHA256-index.json` hashes the retained text evidence, and
`verification-results.json` summarizes the source, control and gate results.
Generated images, exported SDK workspaces and compiler output were removed after
archiving; the persistent `build/genos-data.img` was preserved. These temporary
local artifacts are for handoff, not published or remote CI evidence.

| Check | Result and retained evidence |
| --- | --- |
| Host suites, including eleven coordinator tests | 597 tests passed in `c1-spawn-full-test-fourth.log`; an earlier attempt separately failed on host disk exhaustion. |
| Committed-source physical memory gate | `CARGO_INCREMENTAL=0 cargo xtask test-memory` passed; `c1-spawn-memory-committed.log` and `validation-evidence/1792411862961634000/serial-memory/manifest.txt` retain the ten cutoffs, 32 cycles, image/serial hashes and clean source. |
| Independently built SDK / Ring 3 execution | `test-sdk` passed; `c1-spawn-test-sdk.log` and `validation-evidence/1792411912613874000/serial-sdk/manifest.txt`. This is the existing SDK interface, not complete-request startup. |
| CPU protection | `test-protections` passed all 16 harness regressions and 52 exact-address probes across four feature profiles; `c1-spawn-test-protections.log`, `exception-evidence/` and `serial-protection-manifests.log`. |
| Normal debug/release and recovery | `test-release` and `test-recovery` passed; matching `c1-spawn-test-*.log`, `normal-evidence/` and normal manifests retain source/profile/serial identity. |
| Formatting, strict Clippy for changed targets, dependency directions and Markdown links | Passed. The lexical unsafe inventory is already stale at the starting source: twelve existing file digests differ. It was not refreshed across unrelated changes. `c1-spawn-unsafe-review.txt` compares every changed Rust file to `22fcdc1`: lexical unsafe constructs and nearby safety context are unchanged; the new probe has no unsafe sites. |

**Full-gate execution — Blocked: a host that meets the unchanged VM timing and
storage requirements.** Four attempts are retained without claiming a pass:

- `d0f5a32`: all host suites and fresh-volume/full-validation boots passed, then
  serial input exhausted its 30-second deadline before readiness. See
  `c1-spawn-full-test-first.log` and
  `validation-evidence/1792411271229554000/serial-input/`.
- `702c53e`: a fresh-volume write hit `ATA_COMMAND_TIMEOUT phase=complete`,
  quarantined the volume and failed the gate. See `c1-spawn-full-test-second.log`
  and `validation-evidence/1792411370714793000/serial-persistence-create/`.
- The next unchanged-source attempt failed an existing host storage-transfer test
  with `No space left on device`; `c1-spawn-full-test-third.log` retains it.
  The host then had about 746 MiB available. Only generated compiler output was
  cleared; later host free space rose above 90 GiB.
- With nonincremental compilation, all 597 host tests, storage variants, serial
  input and the deterministic network variant passed. The no-HTTP network boot
  then exhausted its unchanged 30-second deadline during generation stress,
  before readiness. See `c1-spawn-full-test-fourth.log` and
  `validation-evidence/1792411706252798000/network-without-http/`.

A clean control on the original starting commit
`22fcdc194864def7b4dcd57d16292b16de24b6ed` also exhausted the same 30-second
serial-input deadline during generation stress, before readiness. The source
branch was then restored. `c1-spawn-baseline-serial.log` and
`validation-evidence/1792411793810595000/serial-input/` retain that control on the
same matching profile. This reproduces the timing failure without this patch;
it does not qualify the full suite. Commits are retained under the task's
explicit exception for environmental failures.

The new 32-cycle physical probe runs only under `memory-test-faults`, where the
complete suite still requires its exact markers. It adds no repeated construction
workload to ordinary serial/network validation boots. No pre-existing test,
proof, timeout or budget was removed or relaxed. Full-gate reproduction remains
open in addition to the application integration criteria above.

## Retained local tests and remaining work

`cargo test --offline -p kernel --lib native_spawn::tests` runs eleven tests covering
exact grants and explicit confinement; owned startup bytes; invalid/late-invalid
ELF and unsupported ABI/layout; stale, forged, wrong-kind, wrong-rights and
wrong-owner authority; closed/reused stream handles; busy waits and duplicate
stdio; every private backend reservation cutoff; unpublished-drop rollback;
string/count/capacity bounds and each kernel ceiling; and successful stream
cleanup with exact output, EOF and broken-peer observations. The backend cutoff
fixture counts private reservations; it does not allocate or reclaim physical
frames. The real paging probe above adds physical evidence at that seam.
The maximum-count test preserves all eight arguments/environments byte for byte,
and `backend_panic_reclaims_each_partial_reservation_without_moving_streams`
checks host unwind cleanup at every reservation cutoff; the bare-metal kernel
continues to abort on panic.
`cargo test --offline -p kernel --lib stream::tests` additionally checks
the actual stream batch move, full/colliding destination rollback, byte retention
and old wait-token denial.

Remaining: trusted executable/directory registration in the running manager;
a versioned copy-in syscall and runtime startup record; manager construction
adapter with exact slot/handle-budget fault injection (private frame rollback now
has the probe above); scheduler publication
and cancellation; process-wide lifecycle hooks; storage executable loading;
Ring 3 negative/exhaustion/cleanup proofs; and integration of the independently built
[storage utilities](STORED_PROGRAMS.md) with this coordinator's explicit stream
contract. Those utilities now use a bounded adapter to the running manager.
Existing fixed init/shell launches retain their documented
behavior and do not acquire this coordinator's contract. Rollback removes this
internal component and its handle kind, reverts the private process guard to the
previous explicit cleanup, and removes its validation probe/required markers
together. No public ABI or disk-format migration is required.
