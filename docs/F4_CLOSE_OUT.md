# F4.1 and F4.2 criterion and evidence map

**Partial pending execution.** The October 21 continuation extracts the remaining
process state, construction, lifecycle, syscall and copy adapters and migrates
IDT/stack backing to permanent raw CPU claims. It adds observable retirement of
all userspace entry pointers. The criterion map below retains prior evidence;
new rows remain unchecked until clean-source VM/full-suite execution is retained.
There is no external dependency justifying `Blocked`.

## F4.1 criteria

Checked rows cover only the named seam and retained proof. Unchecked rows may
contain implemented slices; their final column names the missing acceptance.

| Criterion | Implementation and retained local evidence | Remaining acceptance |
| --- | --- | --- |
| [ ] Process state | `userspace_state::{UserProcess,ManagedProcess}` and pending records; direct `state_owner_probe` exercises real file authority exhaustion, wrong rights/stale lookup, pending cancellation, generation/request preservation and exact frame reclamation | Retain fresh VM/full execution |
| [x] CPU context | `cpu_context`, `context_slot`, `cpu_local`; [existing context contract](MODULE_DEPENDENCIES.md#cpu-context-and-bounded-scheduling), fresh host tests in the full regression below | No remaining work for the saved-frame/policy slice; architecture assembly remains F4.2 work |
| [x] Scheduler policy | `scheduler::RoundRobin` and `cpu_local::CpuScheduler`; host subset/capacity/fairness tests in the full regression below | Dispatch and wake coordination still belongs with the process coordinator |
| [ ] ELF loading and construction | `native_image::Plan` validates complete input before allocation; [native-image contract](MODULE_DEPENDENCIES.md#native-image-admission); allocation rollback in the full regression below | `userspace_image` now owns these construction/rollback operations; retain fresh allocation-injection/full execution |
| [ ] User-copy | `user_copy::Plan` has full-resolution and page/range rejection host tests; existing protection/copy-out tests in the full regression below | `userspace_copy` now owns adapters through the process-bound `Memory` interface; five new host tests; retain fresh paging/copy-out VM/full execution |
| [ ] Lifecycle | Shared `ProcessKey`/`RequestSequence` identity and existing launch/reap/cancellation/cleanup probes in the full regression below | `userspace_lifecycle` now owns launch/status/kill/reap/parent wait and terminal coordination; retain fresh failed publication/copy-out/teardown VM/full execution |
| [ ] Syscalls | Pure `syscall` decode/actions and CPU-local process entry exist | `userspace_syscall` now owns dispatch/action-to-event adaptation; frame/root checks precede dispatch; retain fresh VM/full execution |
| [x] Typed process handles | `process_handle`; [contract and earlier evidence](MODULE_DEPENDENCIES.md#typed-process-handles), six host tests and real stale-generation VM probe rerun below | None for this metadata/registry seam; target liveness stays lifecycle-owned |
| [x] Typed file handles | `file_handle::FileHandles`; nine new host tests, immutable-metadata compile-fail case, dependency tests and real file/lifecycle/stream probes below | None for this metadata/snapshot/registry seam; pending request validation, VFS commit and copy-out stay coordinator-owned |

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
| [x] Classify every production mutable object | [Ownership map](UNSAFE_INVENTORY.md#mutable-kernel-globals-f42), including CPU aliases, boot publication, IRQ atomics, DMA and assembly symbols | Reclassification must follow each ownership migration; the lexical inventory detects source drift, not semantic classification omissions |
| [ ] Scoped coordinator/IRQ objects without escaping mutable borrows | `ScopedCell`, memory/input/network/storage/entropy/VFS adapters; [scoped contract](COORDINATOR_ACCESS.md), host reentry/exhaustion/cleanup and compile-fail tests rerun below; [retained IRQ campaign](F5_CLOSE_OUT_EVIDENCE.json) | [Caller review](F4_CALLER_REVIEW.md#scoped-coordinator-and-irq-state) records all coordinator/IRQ roots and their aliases, refusal and retirement; retain fresh execution |
| [x] Boot publication | `boot_image::ImageSlot`, `BootClaim`, one-attempt memory/device initialization; host and existing VM phase refusals | No remaining work for the documented immutable-image/phase slices |
| [ ] Permanent CPU/device backing | `PermanentDma` and VirtIO permanent claim; claim/drop/unwind/competition and compile-fail tests rerun below | [Device caller review](F4_CALLER_REVIEW.md#permanent-device-backing-and-hardware-pointers) records CPU/device projections and failed-reset retention; wider DMA hardware qualification stays outside this ownership seam |
| [x] GDT/TSS backing | `arch::{GDT,TSS}` now use permanent claims; three new real-VM refusal fixtures and positive normal/protection boots below | None for the one-shot raw-backing migration; this does not audit all architecture state |
| [ ] IDT and stack backing | `arch::IDT` and all seven stacks now use permanent raw claims; payload-offset/layout host test and five new real-VM refusal schedules | Retain fresh table/stack/entry execution |
| [ ] Assembly entry/return state | `entry_guard.S` retains one assembly owner and active-last retirement; `userspace_entry::enter` checks IF and all-four pointer retirement under ContextSlot publication; [review](F4_CALLER_REVIEW.md#architecture-and-assembly-boundary) | Retain fresh omitted-clear and nested-entry VM schedules |
| [ ] Complete caller-invariant review | [Caller review](F4_CALLER_REVIEW.md) follows every mutable ownership root, including stack-owned records and permanent hardware backing | Retain matching execution. F4.4 semantic review of every unsafe site remains independently open |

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

The BSP claim consumes the boot-stack claim before naked entry. `repr(C)` and
`PermanentDma::payload_offset` supply the actual aligned payload offset to naked
assembly; stack geometry uses the same payload pointer. Six auxiliary claims
are consumed before any clearing or TSS publication. A failed/partial claim is
terminal and never releases authority. Live boot-stack bytes are never cleared.

`init_idt` checks IF and claims once before writing all 256 entries and LIDT.
Only its 4096-byte aligned payload page becomes read-only; the claim atomic is
outside that page, so repeat initialization refuses without a write fault.
The seven stack wrappers plus IDT add 32 KiB of image-reserved metadata/padding;
these pages are never allocator resources. Packed TSS projections, guard geometry
and assembly entry symbol layout retain raw pointers without covering Rust
references. Diagnostics sample usable live stack word bits with assembly MOV;
no reference covers live frames. Emergency NMI/MCE/DF/debug paths remain terminal.

`userspace_entry::enter` is the sole trampoline adapter, inside the existing
ContextSlot publication with IF clear. Assembly saves/captures outside Rust
callbacks, and restores after the scoped callback ends. Leave loads the return
RSP/RIP into caller-saved registers, clears all four words, then restores RSP and
jumps. The void C epilogue restores callee-saved registers/flags. A scalar assembly
observer checks retirement before root restoration/unpublication. Four omitted-
clear fixtures preserve that production observer/refusal and force one stale word.
The [complete ownership-root review](F4_CALLER_REVIEW.md) records mutable aliases,
execution context, hardware lifetime and failure/retirement for the current BSP
profile. It does not complete F4.4's semantic review of every unsafe site.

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
