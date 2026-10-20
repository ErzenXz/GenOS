# F4.1 and F4.2 criterion and evidence map

**Partial.** This October 20 close-out attempt implements typed file ownership
and permanent GDT/TSS backing. It does not complete either roadmap item. The
remaining work is engineering work available on the reference VM; there is no
external hardware, reviewer or wall-clock dependency justifying `Blocked`.

## F4.1 criteria

| Criterion | Implementation and retained local evidence | Remaining acceptance |
| --- | --- | --- |
| Process state | `userspace::UserProcess`, `ManagedProcess`, pending records and `ProcessManager`; full regression evidence below | Move process-owned state and pending-request invariants into an independently testable owner; the state and coordinator still share `userspace.rs` |
| CPU context | `cpu_context`, `context_slot`, `cpu_local`; [existing context contract](MODULE_DEPENDENCIES.md#cpu-context-and-bounded-scheduling), fresh host tests in the full regression below | No remaining work for the saved-frame/policy slice; architecture assembly remains F4.2 work |
| Scheduler policy | `scheduler::RoundRobin` and `cpu_local::CpuScheduler`; host subset/capacity/fairness tests in the full regression below | Dispatch and wake coordination still belongs with the process coordinator |
| ELF loading and construction | `native_image::Plan` validates complete input before allocation; [native-image contract](MODULE_DEPENDENCIES.md#native-image-admission); allocation rollback in the full regression below | Extract `load_elf`, `build_process_from_plan` and `PrivateProcess` construction/rollback, preserving inactive-root destruction and publish-last behavior |
| User-copy | `user_copy::Plan` has full-resolution and page/range rejection host tests; existing protection/copy-out tests in the full regression below | Extract `userspace` copy adapters and their process-bounds obligations; a pure address plan alone does not close this seam |
| Lifecycle | Shared `ProcessKey`/`RequestSequence` identity and existing launch/reap/cancellation/cleanup probes in the full regression below | Extract lifecycle coordination from `ProcessManager`, including failed child publication, failed copy-out and owner teardown |
| Syscalls | Pure `syscall` decode/actions and CPU-local process entry exist | Extract `dispatch_syscall` and its action-to-event adapter, retaining active-root and process identity checks |
| Typed process handles | `process_handle`; [contract and earlier evidence](MODULE_DEPENDENCIES.md#typed-process-handles), six host tests and real stale-generation VM probe rerun below | None for this metadata/registry seam; target liveness stays lifecycle-owned |
| Typed file handles | `file_handle::FileHandles`; nine new host tests, immutable-metadata compile-fail case, dependency tests and real file/lifecycle/stream probes below | None for this metadata/snapshot/registry seam; pending request validation, VFS commit and copy-out stay coordinator-owned |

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
| Classify every production mutable object | [Ownership map](UNSAFE_INVENTORY.md#mutable-kernel-globals-f42), including CPU aliases, boot publication, IRQ atomics, DMA and assembly symbols | Reclassification must follow each ownership migration; the lexical inventory detects source drift, not semantic classification omissions |
| Scoped coordinator/IRQ objects without escaping mutable borrows | `ScopedCell`, memory/input/network/storage/entropy/VFS adapters; [scoped contract](COORDINATOR_ACCESS.md), host reentry/exhaustion/cleanup and compile-fail tests rerun below; [retained IRQ campaign](F5_CLOSE_OUT_EVIDENCE.json) | Complete caller-by-caller audit beyond these bounded adapters remains open |
| Boot publication | `boot_image::ImageSlot`, `BootClaim`, one-attempt memory/device initialization; host and existing VM phase refusals | No remaining work for the documented immutable-image/phase slices |
| Permanent CPU/device backing | `PermanentDma` and VirtIO permanent claim; claim/drop/unwind/competition and compile-fail tests rerun below | Complete CPU/device pointer, mapping, reset/retirement and caller-invariant audit; a permanent allocation does not establish device quiescence |
| GDT/TSS backing | `arch::{GDT,TSS}` now use permanent claims; three new real-VM refusal fixtures and positive normal/protection boots below | None for the one-shot raw-backing migration; this does not audit all architecture state |
| IDT and stack backing | `arch::IDT`, `BOOT_STACK`, `INTERRUPT_STACK`, `PRIVILEGE_STACK`, `DOUBLE_FAULT_STACK`, `NMI_STACK`, `MACHINE_CHECK_STACK`, `DEBUG_STACK` remain raw; guarded/readonly mappings exist | Convert access while preserving isolated read-only IDT page, naked-entry symbol layout, live stack access and terminal emergency policy; test repeat/forbidden access and entry faults |
| Assembly entry/return state | `entry_guard.S` config/parent/active and `userspace` return RSP/RIP/xstate/segments still use raw backing; [entry audit work list](CPU_LOCAL.md#f53-and-f54-acceptance-checklists) | Establish explicit ownership interfaces and complete caller audit, preserving packed-TSS slots, raw pointers and active-last retirement; retain negative and cleanup VM schedules |
| Complete caller-invariant review | Scoped contracts and GDT/TSS review below cover named slices only | Audit every remaining raw boundary for aliasing, allowed execution context, hardware lifetime, failure containment and reference escape. F4.4 also remains independently open |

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

## Retained execution

Execution records will be added here only after clean committed-source runs.
Generated images and Cargo output are not retained as source evidence. Earlier
[scope/IRQ evidence](F5_CLOSE_OUT_EVIDENCE.json) is historical evidence on its named
commits; it does not stand in for rerunning this implementation.
