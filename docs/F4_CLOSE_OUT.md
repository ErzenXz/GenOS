# F4.1 and F4.2 criterion and evidence map

**Implemented, local evidence (October 27).** Every F4.1/F4.2 criterion below has
an implementation, caller review and retained local proof. The clean committed
continuation `a112f66` passed the unchanged full `cargo xtask test` through the
machine-wide locked runner. [Result/source identity](evidence/f4-qualified/result.json),
[complete output](evidence/f4-qualified/full-test.txt) and [hashed text artifacts](evidence/f4-qualified/index.json)
are retained independently of regenerable output. This closes these scoped
architecture criteria; it does not promote the containing gate or release level.

The source review found no remaining F4.1 extraction/failure/cleanup seam. It
accounted for all ten `HandleKind` variants, including the already extracted
endpoint/socket/stream/executable owners and scalar console/lifecycle admission.
For F4.2 it found and corrected newer growth-provider, AP-parking and isolated
VM-probe root classifications. Their [caller contracts](F4_CALLER_REVIEW.md#feature-scoped-ownership-roots-october-26-close-out-review)
cover publication, context, aliasing, refusal and retention. The [checked root
records](kernel-ownership.json) cover all 89 initialized lexical static declaration
occurrences, including aliases/features/host fixtures. Nine admission regressions
reject missing/stale/duplicate records, repeated names, macro static definitions
and forwarded items, symlinks and invalid contracts; capacity and cleanup/reuse
also pass. This is conservative lexical admission, not macro expansion, field
inference or a substitute for semantic caller review.

Within the qualified continuation, no kernel runtime source changed from
starting `79916aa`. Historical capsules below preserve their original source identities and outcomes, including failed
runs. Both continuation attempts interrupted for ownership-tool corrections are
retained as interrupted, without claiming a test failure or a pass. No tests,
budgets or VM profiles were weakened. No KVM, physical hardware, human-reviewer
or multi-day qualification is required for these seams. Broader DMA/hardware,
SMP runtime and release qualifications retain their separate criteria.

The full-run qualification above belongs to `a112f66`, not the later merge
with storage-import and TCP changes on `roadmap/codex-2026-10-14`. References to
the "current" full run or whole-run proof below mean that qualified continuation.
[Merge validation](MERGED_DA_DE_AUDIT.md) is recorded separately: clean
`74241df` passed the full locked suite on the combined source. Retaining this
historical capsule does not change its original source identity.

## F4.1 criteria

Checked rows cover the named seam and retained proof. The current full output
above contains the host tests and VM workflows; dated links below retain the
original specialized evidence rather than claiming a new run on that old source.

| Criterion | Implementation and retained local evidence | Remaining acceptance |
| --- | --- | --- |
| [x] Process state | `userspace_state::{UserProcess,ManagedProcess}` and pending records; [real owner probe](evidence/f4-close/system/validation-evidence/1792540659534714000/serial-persistence-create/serial.log) records `PROCESS_OWNER_READY` for capacity/rights/stale denial, pending read cancellation, generation/request preservation and exact reclamation | Current whole-run proof above |
| [x] CPU context | `cpu_context`, `context_slot`, `cpu_local`; [current 742-test kernel/full run](evidence/f4-qualified/full-test.txt), [19 compile-fail checks](evidence/f4-qualified/compile-fail.txt) and the passing validation boot above | Current whole-run proof above |
| [x] Scheduler policy | `scheduler::RoundRobin` and `cpu_local::CpuScheduler`; subset/capacity/fairness tests in the same kernel run, plus real scheduling in the passing validation boot | Dispatch and wake coordination remains with the coordinator by design; current whole-run proof above |
| [x] ELF loading and construction | `native_image::Plan` plus `userspace_image::{load_elf,build_process_from_plan,PrivateProcess}`; host admission tests and real private-child startup-copy rollback in the passing validation boot | Passing merged `b5f733f` [all-cutoff serial proof](evidence/cd-ce-cf/memory-serial.txt) and [clean full result](evidence/cd-ce-cf/result.json) resolved the historical rerun gap; current continuation qualification above |
| [x] User-copy | `userspace_copy::Memory` binds the extracted adapters to one process space; [five host regressions](evidence/f4-close/commands/targeted-copy.txt), plus `USER_COPY_READY` and failed copy-out/stale-request proofs in the passing validation boot | Current whole-run proof above |
| [x] Lifecycle | `userspace_lifecycle` owns launch/status/kill/reap/child wait and terminal coordination; `USER_ROLLBACK_FULL_TABLE_OK`, `USER_ROLLBACK_LAUNCH_REFUSED_OK`, `USER_ROLLBACK_COPYOUT_OK`, `USER_ROLLBACK_CANCELLATION_OK` and supervisor/257-launch stale-generation proofs in the passing validation boot | Current whole-run proof above |
| [x] Syscalls | `userspace_syscall` owns action-to-event adaptation after captured-frame/active-root checks; host decode tests and real Ring 3 lifecycle/file/stream/socket/console probes in the passing validation boot | Current whole-run proof above |
| [x] Typed process handles | `process_handle`; current host tests in the full run and real stale-generation/lifecycle probes in the passing validation boot | None for metadata/registry seam; target liveness remains lifecycle-owned |
| [x] Typed file handles | `file_handle`; nine host tests, immutable-metadata compile-fail proof and direct file-owner exhaustion/reuse/cleanup VM probe | None for metadata/snapshot/registry seam; VFS commit and copy-out remain coordinator-owned |
| [x] Typed endpoint send/receive handles | `endpoint::EndpointState` owns generation/role/queue metadata; publish-after-registration, close/clear/retire, exhaustion/stale/revocation tests and real cross-owner delivery are covered by the current full run | Cross-process routing remains coordinator-owned by design |
| [x] Typed socket handles | `socket::SocketSet` owns owner/generation/socket metadata and close/owner cleanup; new/accepted socket registration refusal closes the unpublished socket in the coordinator; negative/exhaustion/cancellation tests and VM network proof pass in the current full run | Transport dispatch remains coordinator-owned by design |
| [x] Typed stream handles | `stream::StreamPool` owns endpoint metadata and buffers; `userspace_stream` adapts exact-owner operations; capacity, wrong kind/owner, copy failure, cancellation and close/owner cleanup tests pass | Pending process requests remain process-owned |
| [x] Typed executable handles | `stored_program::Handles` owns publish-last image metadata; exact kind/rights/generation checks and revoke-before-drop close/clear; invalid image, exhaustion/stale/cleanup proof passes | Candidate process construction remains `userspace_image`-owned |
| [x] Typed console/lifecycle handles | `syscall` owns exact scalar typed admission; `userspace_state::ManagedProcess` registers both and clears registry/zeros authority on cleanup; syscall/owner host and real supervisor/console/denial probes pass | These scalar capabilities have no separate mutable metadata owner |
| [x] Required full regression | Clean `a112f66` [full result](evidence/f4-qualified/result.json) and [complete output](evidence/f4-qualified/full-test.txt); current allocation, protection, normal/release/recovery, network/SDK and console/device workflows pass | None for F4.1; historical failures remain retained |

## Remaining process adapter boundaries

`userspace_state` owns process/pending records and local registry cleanup; fields
are visible only inside the userspace parent and its adapters. `ProcessManager`
retains serialized event coordination and scheduling, not a second process owner.
The direct owner probe bypasses scheduler/syscall handling while exercising real
paging, typed file metadata/snapshots and the shared registry. Cleanup cancels a
pending read, revokes all old handles, preserves spent generations/request IDs,
permits fresh authority, and returns frame/active counters exactly to baseline.
The existing terminal, supervisor, cancellation and stale-request VM probes
exercise the remaining pending-record interactions through the coordinator.

`userspace_image` creates inactive roots, maps a fully validated immutable ELF
plan, and rolls back partial construction. `PrivateProcess` owns a built child
until publication. Failed authority/startup admission drops that guard and
reclaims the child; successful publication transfers it once into a managed
record. The construction dependency check refuses coordinator/registry imports.

`userspace_lifecycle` is a coordinator extension with the same exact request and
incarnation checks, copy-before-reap ordering and revocation-before-frame cleanup.
`userspace_syscall` adapts pure decoded actions only after validating the captured
frame and active root. Entry obtains the process via the same checked scoped slot.
No new process identity, handle layout, ABI, queue budget or error code is added.

`userspace_copy::Memory` binds range validation and byte transfer to the same
process address space. The sole production implementation uses paging's owned
physical aliases and whole-copy page resolution. Background completion may target
an inactive root; syscall entry checks active-root authority separately. Backend
failure returns no copied payload; EOF still validates a live writable address.
The host tests exercise adapter contracts; the real paging/VM regressions prove
ownership, mapping permissions, rollback and failed copy-out separately.
`FileWriteBuffer` now keeps its byte/length fields private, with bounded prefix
publication. No user-memory reference leaves any adapter.

Rollback restores these modules and parent adapters together; their owned records
and destruction paths cannot be independently reverted safely. No disk migration
is involved. The move is larger than the review-size guideline because each
existing constructor/lifecycle/action match must remain whole; new behavior is
limited to pointer retirement/refusal, record-owner validation and backing claims.

## Typed file owner contract

`FileHandles` owns the four metadata slots, immutable diagnostic snapshots, PID
encoding and per-owner generation together. `ManagedProcess` retains the single
shared `HandleTable`; the file module cannot perform VFS I/O, copy to userspace,
launch, dispatch or complete a request. The dependency rule rejects those
imports, including grouped/aliased imports, and rejects renderer access to file
authority. This is a conservative lexical rule, not a full call-graph analysis.

Allocation validates rights and snapshot metadata before spending a generation.
A full metadata table spends none. Failed shared-registry registration spends a
generation and preserves existing authority, including an identically encoded
handle of another kind. Failed snapshot attachment revokes only the newly added
registry entry. Metadata publishes last. Close revokes authority before discarding
metadata and snapshots; failed revocation preserves them for diagnosis. Successful
move/remove uses the same close operation for every exact case-insensitive matched
path, and refuses on an inconsistent registry rather than discarding the evidence.
Prefix/descendant paths and failed VFS operations are unaffected.

Only immutable metadata borrows leave the owner. Cursor advance/truncate are
explicit operations; no mutable capability or snapshot table is exposed. The
existing malformed-kind spawn fixture uses an explicit validation-only setter,
which is absent from normal kernels. The coordinator still checks request ID,
owner incarnation, pending path/offset and successful copy/I/O before these calls.
Owner cleanup first clears the shared registry and then file metadata/snapshots.
It preserves spent generations. As before, a new process record with a reused PID
starts its own sequence; this is local-registry isolation, not boot-global replay
protection across owner lifetimes.

The prior `generation << 8` could spill into PID bits. For odd PID 7, generation
`2^48 + 1` encoded exactly the first handle again. The retained regression in
`exhausted_generation_never_spills_into_pid_or_restarts_after_cleanup` records that
counterexample. Generation `2^48 - 2` is now the last issued value; the reserved
terminal generation refuses forever, including after close/cleanup. The open
pre-admission check includes generation availability before any VFS mutation. As
before, a later registry collision can still refuse publication; this module does
not roll back already committed VFS I/O. Handle bit
layout, capacities, rights and ordinary error codes are unchanged. Rollback must
restore the file module and coordinator adapters together; reverting the generation
check also restores the overflow defect. No persistent migration is involved.

## F4.2 criteria

| Criterion | Implementation and retained local evidence | Remaining acceptance |
| --- | --- | --- |
| [x] Classify every production mutable ownership root | [Ownership map](UNSAFE_INVENTORY.md#mutable-kernel-globals-f42), [complete root/caller review](F4_CALLER_REVIEW.md), [checked static records](kernel-ownership.json), [matching lexical inventory](evidence/f4-close/commands/targeted-inventory.txt) | Reclassification follows future ownership changes; inventory alone is not semantic review |
| [x] Scoped coordinator/IRQ objects without escaping mutable borrows | `ScopedCell` and coordinator/IRQ adapters; caller review, current reentry/exhaustion/cleanup host tests and [19 compile-fail checks](evidence/f4-qualified/compile-fail.txt) | Current whole-run proof above; per-site unsafe review retains separate F4.4 evidence |
| [x] Boot publication | `boot_image::ImageSlot`, `BootClaim`, one-attempt initialization and host phase/publication refusals; real table/IF refusal cases | Current whole-run proof above |
| [x] Permanent CPU/device backing | `PermanentDma` plus [device pointer/reset-retention review](F4_CALLER_REVIEW.md#permanent-device-backing-and-hardware-pointers); [seven claim/drop/unwind/competition/layout tests](evidence/f4-close/commands/targeted-permanent.txt), production reset/quarantine host tests | No claim of broader DMA hardware qualification, device quiescence after unknown reset, or SMP |
| [x] GDT/TSS backing | Permanent raw claims and packed field projections; [retained table campaign](evidence/f4-close/commands/system-tables.txt), passing real validation boot and three nested faults | Current whole-run proof above |
| [x] IDT and stack backing | Permanent claims preserve isolated read-only payload, guard geometry and naked-entry payload offset; same eight-case table/stack campaign, layout host test and three real nested-fault cases | Current full CPU-protection/profile matrix retained above |
| [x] Assembly entry/return state | `userspace_entry::enter` scopes the trampoline to ContextSlot and checks IF/all-four retirement; [four omitted-clear VM cases](evidence/f4-close/commands/system-retirement.txt), [three nested faults](evidence/f4-close/index.json) and [caller review](F4_CALLER_REVIEW.md#architecture-and-assembly-boundary); entry guard retains active-last retirement | Current whole-run proof above; no recoverable arbitrary nesting or SMP claim |
| [x] Complete mutable-root caller-invariant review | [Caller review](F4_CALLER_REVIEW.md) covers aliases, context, raw hardware lifetime, refusal/retirement and reference escape for every current ownership root; matching targeted/VM proof is retained | Per-site unsafe review has its independent [F4.4 evidence](F4_UNSAFE_REVIEW.md) |
| [x] Required full regression | Clean `a112f66` [full result](evidence/f4-qualified/result.json); unchanged TCG protection/allocation/normal/release workflows and current root-admission tests pass | None for F4.2 on the stated profiles |

## GDT/TSS caller review

Production has one `init_gdt` call, inside `arch::init` after the irreversible BSP
table-init gate and with IF clear. It checks IF before claiming either allocation,
claims GDT then TSS, and refuses a consumed claim before writing tables or clearing
auxiliary stacks. Failure is terminal, with an exact reason marker. A partial
claim is intentionally never released or retried. Boot-level recovery is a new
boot; there is no cleanup that can return hardware-owned backing to an allocator.

`PermanentDma` supplies static `UnsafeCell` provenance and noncloneable CPU claims;
these tables do not perform DMA. Local tokens yield raw pointers only. TSS packed
fields use raw field projections and unaligned writes, with five bounded IST
indices and `rsp[0]`. `EntryConfig` receives those exact field addresses. LGDT and
the TSS descriptor receive the claimed payload addresses, never the wrapper's
address. GDT descriptor values and TSS layout are unchanged. Hardware may update
GDT accessed/busy bits and entry assembly may update TSS IST fields after
publication, when Rust no longer reads/writes them. No Rust reference covers
either table. Token drop does not end allocation lifetime or reauthorize access.
The shared primitive's `T: Send` Sync contract and non-Sync/noncloneable claim
compile-fail tests apply; the migration adds no unsafe Send/Sync implementation.

The three fixture patches add only call sites/prior TSS claim. The complete
production `init_gdt` implementation remains intact. They test second GDT claim
after real table publication, TSS denial after a successful GDT claim but before
publication, and IF-enabled refusal after normal IRQ initialization. Strict log
and live-QMP validation reject faults, wrong refusal reasons, reordered/duplicate
proofs and continuation. Normal debug/release, Ring 3 and protection VM workflows
separately exercise real LGDT/LTR/IST use. Rollback restores both static declarations
and their raw-pointer initialization together with the entire kernel image; no
userspace ABI, persistent format or live table replacement is introduced.

## IDT, stack and entry caller review

The BSP claim consumes the boot-stack claim before naked entry. `repr(C)`, checked `Architecture` field offsets and
`PermanentDma::payload_offset` supply the actual aligned payload offset to naked
assembly; stack geometry uses the same payload pointer. Six auxiliary claims
are consumed before any clearing or TSS publication. A failed/partial claim is
terminal and never releases authority. Live boot-stack bytes are never cleared.

`init_idt` checks IF and claims once before writing all 256 entries and LIDT.
Only its 4096-byte aligned payload page becomes read-only; the claim atomic is
outside that page, so repeat initialization refuses without a write fault.
IDT and stack wrappers live inside the permanent `cpu::BSP_ARCH` companion;
their metadata/padding and payload pages are never allocator resources. The
incoming `9d651ff` layout added 32 KiB of wrapper metadata/padding; that
historical measurement does not independently measure the merged companion. Packed TSS projections, guard geometry
and assembly entry symbol layout retain raw pointers without covering Rust
references. Diagnostics sample usable live stack word bits with assembly MOV;
no reference covers live frames. Emergency NMI/MCE/DF/debug paths remain terminal.

`userspace_entry::enter` is the sole trampoline adapter, inside the existing
ContextSlot publication with IF clear. Entry and all four return words remain
fields of `BSP_ARCH`, addressed through the shared checked Rust layout offsets. Assembly saves/captures outside Rust
callbacks, and restores after the scoped callback ends. Leave loads the return
RSP/RIP into caller-saved registers, clears all four words, then restores RSP and
jumps. The void C epilogue restores callee-saved registers/flags. A scalar assembly
observer checks retirement before root restoration/unpublication. Four omitted-
clear fixtures preserve that production observer/refusal and force one stale word.
The [complete ownership-root review](F4_CALLER_REVIEW.md) records mutable aliases,
execution context, hardware lifetime and failure/retirement for the current BSP
profile. It does not complete F4.4's semantic review of every unsafe site.

## October 21 retained execution and blocker

Historical status below is preserved. The later passing merged
[result](evidence/cd-ce-cf/result.json) resolved this deadline blocker. Current
continuation qualification is recorded at the top of this document.

Implementation source is `9d651ffb9b53cac794059c6d215f6565ccff7ea7`.
The [capsule index](evidence/f4-close/index.json) retains raw text and hashes
outside regenerable `build/` and `target/`. It records qualification as **blocked**,
not passed. Passing targeted commands include five copy-adapter tests, seven
permanent-claim tests, seventeen compile-fail tests, 103 xtask tests, 237 Python
harness tests, eight dependency tests, strict library/normal/validation Clippy,
formatting, docs and the reviewed unsafe inventory. The failed full runs also
passed all 613 kernel host tests and their other host prerequisites.

All fifteen real-VM cases passed on clean implementation source with matching
`genos-q35-tcg-v4`, Rust 1.97.0 and QEMU 11.1.2 under ARM-hosted TCG: eight
GDT/TSS/IDT/stack claim/IF cases, four omitted return-RSP/return-RIP/xstate/segment
clear cases, and IRQ page-fault/NMI/machine-check containment. Each retains fixture
patch, build output, image/source identity, raw serial and live QMP proof.
The first full run completed persistence-create and persistence-restore validation
boots, including the direct process-owner, lifecycle, stale-request, failed-copy
and 257-launch proofs. It did not complete the subsequent serial-input phase.

Five full attempts, all on the same clean implementation source, remain failed:

- [Attempt 1](evidence/f4-close/commands/full-input-deadline-1.json): 30-second serial-input deadline; boot ready at 29,041 ms; the fresh challenge was issued and echoed before timeout.
- [Attempt 2](evidence/f4-close/commands/full-input-deadline-2.json): same deadline before challenge issuance.
- [Attempt 3](evidence/f4-close/commands/full-create-deadline-3.json): 60-second persistence-create deadline while the 257-launch probe was still progressing.
- [Attempt 4](evidence/f4-close/commands/full-create-deadline-4.json): same deadline during late console/service validation.
- [Attempt 5](evidence/f4-close/commands/full-create-deadline-5.json): same deadline under renewed host contention.

Attempts 4/5 used `RUST_TEST_THREADS=1` and `CARGO_BUILD_JOBS=2` to reduce host
concurrency. No test, VM profile, validator or deadline was weakened or skipped.
[Timestamped host samples](evidence/f4-close/commands/host-load.txt) and command
logs retain severe contention; one retained load average was 87.54 and an SDK
build rose from about 0.6 seconds to 21.67 seconds. These are environment
observations, not a controlled performance comparison or complete root cause.

Two clean-source diagnostics temporarily selected the exact starting commit
`9c0bdae8d25a610621cd31ca924b125e1d61998d` in this worktree and restored the F4
branch afterward. [The first](evidence/f4-close/commands/baseline-serial.json)
failed `USER_COORDINATION_FAILED`; [the second](evidence/f4-close/commands/baseline-serial-2.json)
reproduced the 30-second serial-input deadline before challenge issuance. The
implementation commits are kept under the requested environmental-failure
exception. No other job was stopped and no reset/rewrite of earlier commits was
performed. This does not claim absence of an unmeasured performance regression.

The outstanding dependency is an execution window that can finish the existing
reference VM budgets, followed by fresh all-cutoff allocation/protection/normal
and release qualification and a complete `cargo xtask test`. Those workflows were
not reached by these full attempts. Both roadmap items remain unchecked. F4.4,
wider DMA/hardware qualification and SMP remain outside this close-out slice.

Replay passing proofs and the explicitly failed qualification records without a
VM, and verify rejection of changed/missing/falsified proof:

```sh
python3 docs/evidence/f4-close/replay.py
python3 docs/evidence/f4-close/replay_checks.py
```

The historical capsule below still replays its original three table cases; its
helper now pins that historical set rather than importing the expanded campaign.
All historical raw proofs are preserved. No binaries or build trees are retained
in the new capsule.

## Retained execution

Implementation commits are `9df3fcc` (file owner and exhaustion fix) and `2781d6e`
(permanent GDT/TSS backing, fixtures and criterion map). On clean
`2781d6e90ae2bb1881af943aecc61cfbfbaedcf0`, `cargo xtask test` passed end to end
in 1,368.93 seconds on October 20, with 570 kernel host tests, 93 xtask tests,
all 52 individual CPU protection profiles, validation/network/SDK/allocation
rollback, normal/release/recovery boots, session recovery, scripting, pipelines,
power and the final console workflow. This is local evidence on the matching
`genos-q35-tcg-v4` profile (Rust 1.97.0, QEMU 11.1.2, TCG); no remote integration
or release qualification is claimed.

The [full command log](evidence/f4/full-test.txt), [clean-source exit record](evidence/f4/full-test.json)
and [artifact hash index](evidence/f4/index.json) are tracked independently of
regenerable `build/` and `target/` output. The log SHA-256 is
`496fe88d07fdccfd770a53c0c5c053a11ae15025cf2970f96fb439eacdc38342`.
The index retains all raw text campaign artifacts, including earlier failed
attempts; artifact count is not a count of successful campaigns.

The [targeted command records](evidence/f4/targeted/manifest.json) and their
per-command logs retain 16 passing commands on the same clean commit: nine
file-owner tests; six permanent-claim tests; 17 compile-fail tests (including
immutable file metadata); 93 xtask tests; strict library/normal/validation+fault
binary Clippy; five table-harness, six dependency, two test-wiring and 16 inventory
regressions; dependency/inventory/docs checks, formatting and whitespace.

The three new table-refusal cases retain raw serial, live-QMP transcripts,
fixture patches, build logs, source/archive/image hashes and matching environment:

- [Second GDT claim after actual publication](evidence/f4/system/arch-table-access-evidence/1792494645358426000/gdt-repeat/manifest.json).
- [TSS already claimed before publication](evidence/f4/system/arch-table-access-evidence/1792494645358426000/tss-preclaimed/manifest.json).
- [IF-enabled access before either claim](evidence/f4/system/arch-table-access-evidence/1792494645358426000/if-enabled/manifest.json).

Three unchanged production containment fixtures also passed on this commit and
retain actual entry/IST use with the migrated TSS: [IRQ page fault](evidence/f4/system/fault-containment-evidence/1792495032452035000/irq-pf/manifest.json),
[IRQ NMI](evidence/f4/system/fault-containment-evidence/1792495068501544000/irq-nmi/manifest.json)
and [IRQ machine check](evidence/f4/system/fault-containment-evidence/1792495105893907000/irq-mce/manifest.json).
They establish the named terminal nesting schedules, not arbitrary recoverable
nesting or a complete architecture caller audit.

Replay all retained file hashes, the full-suite exit/source record, targeted
results, table serial/QMP validators and nested-fault serial/QMP validators without
rebuilding or running a VM:

```sh
python3 docs/evidence/f4/replay.py
python3 docs/evidence/f4/replay_checks.py
```

[Replay rejection checks](evidence/f4/replay-checks.txt) retain acceptance of the
original capsule and rejection of changed bytes, a missing artifact, a falsified
full-suite source identity even with its hash updated, and an omitted table
fixture even when its hash records are removed. Checks mutate temporary copies.

Seven earlier full attempts on the same implementation commit remain failed
records: [host TCP 18080 already occupied](evidence/f4/full-port-conflict.json);
[a 120-second network marker timeout](evidence/f4/full-network-timeout.json);
[two](evidence/f4/full-boot-timeout.json) [30-second input deadlines](evidence/f4/full-input-deadline.json);
and [three](evidence/f4/full-no-http-deadline.json) [no-HTTP](evidence/f4/full-no-http-deadline-2.json)
[deadlines](evidence/f4/full-no-http-deadline-3.json). Their complete command logs
and original manifests/serial logs remain in the index. Some deadline runs
reached and echoed a fresh challenge before missing the closing gate. Host load
varied, but no root cause is asserted for the network-marker timeout and no
controlled performance qualification is claimed. No other process was stopped.

A diagnostic comparison temporarily checked out the exact starting commit
`bfe3596` in this worktree and restored the F4 branch afterward. Both
[the starting source](evidence/f4/baseline-network.json) and
[unchanged F4 source](evidence/f4/current-network.json) passed isolated
`cargo xtask test-network`; no-HTTP readiness was 25,868 and 25,491 ms respectively.
This is a sequential diagnostic, not a benchmark. The final full run then passed
without source, deadline, port, budget or validator changes.

The two implementation commits separate file ownership from architecture backing.
File metadata, snapshot attachment and registry revocation moved together because
splitting their lifetime would leave an invalid intermediate owner. Most new
handwritten code is failure/exhaustion/cleanup regression coverage; inventory and
raw evidence changes are generated context records. The following evidence commit
changes only documentation and this replay capsule. Regenerable images and build
trees are removed after retention. Earlier [scope/IRQ evidence](F5_CLOSE_OUT_EVIDENCE.json)
remains historical on its named commits; it does not replace these fresh runs.


## October 27 qualified continuation

The qualified continuation [capsule](evidence/f4-qualified/index.json) retains the
complete locked full run, clean-source identity, targeted tooling/replay results,
19 compile-fail tests and raw text system proof. Its named source `a112f66` has
the same kernel tree as starting `79916aa`; changes add ownership admission and classification/review records.
The two interrupted full attempts were stopped before editing source for further
ownership-guard corrections; their logs and explicit nonpassing records remain
under `attempts/`. One intermediate guard check rejected diverging-function syntax;
the corrected code adds that regression and passes before final qualification.

The close-out review covers private construction rollback, exact request and
incarnation checks, copy-before-reap, revocation-before-frame reclamation, each
typed authority owner, scoped borrow escape/refusal, boot/permanent backing and
assembly entry/retirement. Original table/retirement/nested-fault campaigns remain
on their named sources, with the merged architecture companion additionally
covered by the [CPU-local caller/evidence map](CPU_LOCAL.md). Feature-only roots
retain their explicitly named scopes; no SMP runtime or broader device support
is inferred from classification.

Rollback restores the ownership checker, its full-gate calls and records together;
no runtime, ABI or persistent format migration is involved. Future root additions
must supply a classification and caller contract before admission. Semantic
changes inside existing roots still require review; a name/count match cannot
prove those obligations.

## October 27 merge validation

The merge of `codex/DD-f4.1-f4.2` into `roadmap/codex-2026-10-14`
retains both the ownership admission checks and the storage-import CLI/tests.
The only conflicted source records were the `xtask` hash and line count in the
unsafe inventory and review manifest; both now match the combined source.

On the resolved merge source, the locked feature-enabled `xtask` build passed,
as did all 136 default `xtask` tests and eight feature-enabled storage-import
tests. The storage-import CLI roundtrip/refusal/cleanup checks, growth-provider
C sanitizer/freestanding checks, nine ownership regressions, 16 unsafe-inventory
regressions, nine unsafe-review regressions and eight dependency-rule regressions
passed. Both unsafe source checks, the ownership/dependency checks, Markdown
links and the retained F4 capsule/rejection replay checks also passed.

An additional `test_kernel_test_wiring.py` discovery check failed because its
`CASES` map omits six existing network/virtio test files. Git-object comparison
confirmed the same six omissions on the pre-merge target branch (and five on
the incoming branch); this is a pre-existing check failure, not a regression
introduced by this merge. No complete VM/full regression was rerun for this
merge; the retained `a112f66` full qualification remains on its named source.
