# CPU-local ownership on the BSP

The default/R1 contract below remains unchanged. The separate non-default
[AP parking experiment](SMP_PARKING.md) starts APs only into permanent terminal
records and isolated page tables; it never admits them to runtime scheduling.

The current-process binding uses `kernel::context_slot::ContextSlot<UserProcess>`.
The slot holds a raw publication pointer and an atomic borrow flag; it does not
return a global mutable reference. It is one part of F4.1/F4.2/F5.3. It is not an
SMP lock or proof that all CPU-local/global objects have been audited.

## Publication and access

`run_slice` saves IF, disables ordinary interrupts, validates the return context
and copies the address-space value. It derives one process pointer from its
exclusive owner borrow, then suspends use of that owner reference. The slot
publishes the pointer only around CR3 activation, the user trampoline and kernel
root restoration. Its private guard clears publication before prior IF is
restored. Nested dispatch cannot replace a live binding.

The process remains stationary/live in the caller's storage throughout that
scope. Assembly xstate/selector pointers derive from that same publication
pointer, without reborrowing the original owner reference. Assembly accesses
those fields before and after Rust entry callbacks, never during a Rust mutable
borrow. The GPR/return frame resides separately on the IRQ/privilege TSS stack.

Timer preemption, process-local fault termination and syscall entry call the
private `with_current_process` adapter. It unconditionally requires IF clear
and the Process execution rank before asking the slot for a higher-ranked callback borrow. A second access is
refused before dereference and reports `CPU_LOCAL_ACCESS_REJECTED policy=halt`.
The private guard releases the borrow before the adapter returns to assembly.
Callbacks return owned values, may not enable interrupts or dispatch another
context, and cannot return a reference tied to the temporary process borrow.
Syscall action handling is separate from that entry adapter.

Successful timer capture now only saves the frame, publishes `Preempt` and
increments the kernel counter. After the trampoline returns, `run_slice` restores
the kernel root, unpublishes the binding and restores prior IF before validating
and copying the ABI counter to the process's user mapping and tracing its first
preemption. A failed copy terminates that same process through the existing fault
path before the coordinator handles its event. Invalid timer frames publish a
pending fault consumed after coordinator resumption and caller IF restoration; see the audit and remaining latency
criteria in [IRQ guards](IRQ_GUARDS.md).

An empty slot gives timer/fault callers `false` and retains the existing missing
process syscall result. A duplicate publication is a fatal kernel invariant
failure. Borrow rejection is a software ownership denial; it does not pretend
to be a CPU exception. Host unwinding releases both guards. Kernel panic/fatal
entry halts and provides no recoverable unwinding promise.

## Mutable-object classification and unsafe obligations

| Object | Owner and lifetime | Exclusion and retirement |
| --- | --- | --- |
| Boot phase / GDT / IDT | BSP boot owner; tables filled once before LIDT | Irreversible architecture/controller completion phases; no later IDT setters; controller reentry and premature enablement halt; see [interrupt admission](INTERRUPT_ADMISSION.md) |
| `INIT_IMAGE` / `SHELL_IMAGE` | Boot publisher, then immutable boot-lifetime bytes | One atomic publication; no replacement, mutable borrow or integer pointer reconstruction |
| `CPU_PAGING` | One record for the admitted BSP | Permanent supervisor root, irreversible bootstrap/sealed phase; active-root copies published after CR3 readback with IF clear |
| PS/2 `STATE` / `ACCESS` | IRQ-shared on the admitted BSP | One masked, non-escaping scope for decoders, queue, bounds and all observations; borrow/publication end before IF restores |
| Memory `STATE` / `ACCESS` | BSP memory coordinator; boot then ready | One masked, reentry-checked scope for bitmap, ledger, fault counter and snapshots; initialization once with IF clear |
| VirtIO DMA allocation / claim | Permanent static bytes; one driver CPU owner | Irreversible static claim before discovery; no drop/failure/reset-based reclamation; token is neither Clone nor Sync; see [DMA obligations](PERMANENT_DMA.md) |
| Ping/ABI/report/output totals | Atomic syscall diagnostics; no allocation or handle authority | 64-bit saturating totals preserve exact initial boot counts and never wrap; see [lifecycle regression](LIFECYCLE_QUALIFICATION.md) |
| `CURRENT_PROCESS` binding | One admitted BSP; per-slice publication | Owner reference suspended; kernel root restored before publication clears; IF restored last |
| Slot access flag | One synchronous entry callback | Set before dereference; nested access denied; private scope guard releases before assembly resumes |
| `UserProcess` fields | Coordinator outside a slice; scoped entry borrow during a slice | No owner access while published; reclaim occurs only after leaving the slice |
| xstate/selector field pointers | Trampoline for the current slice | Same process pointer provenance; raw assembly access outside Rust borrow scopes; cleared before trampoline exit |
| GPR/return frame | IRQ/syscall assembly on a guarded TSS stack | Disjoint from process storage; Rust borrow ends before restore/nonlocal exit |

Both public slot operations are unsafe: adapters must supply one owning CPU,
stationary/live storage, suspended owner access, and IRQ/emergency exclusion.
Atomics do not establish those conditions or make cross-CPU access safe. There
is no new unsafe `Send`/`Sync` implementation. The BSP admission gate and assembly
nested-entry guard remain required. Emergency/NMI/#MC paths cannot enter these
Rust callbacks. The complete unsafe inventory still needs its wider caller audit.

Before SMP, each admitted CPU needs its own runtime record and scheduler
companion plus independently reviewed synchronization. The current
slot is a reusable boundary for that work, not a second-CPU implementation.
The [single-BSP interrupt-sharing and order audit](IRQ_GUARDS.md) is now
locally qualified. The [architecture companion and caller audit](#october-21-architecture-boundary-and-delivery-evidence)
now cover per-CPU assembly return state. Wider coordinator/device ownership
and masked-duration qualification remain open. See
[SINGLE_CORE.md](SINGLE_CORE.md), [FAULT_CONTAINMENT.md](FAULT_CONTAINMENT.md) and
[KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md).

## Verification

Seven host tests cover empty access, owned results/mutation, duplicate publication,
reentrant borrow denial, unwinding/reuse, repeated contexts and assembly field
pointer provenance across successive Rust entries. A compile-fail doctest rejects
returning the mutable reference. The seven tests are included in the pinned Miri
scope with strict provenance; hardware/assembly remains excluded.

`python3 tools/test_fault_containment.py --case syscall-borrow` builds an immutable
fixture that requests a second borrow inside real Ring 3 syscall dispatch. It
changes only the deliberate call/window, leaving the production slot, adapter and
entry guard intact. The evidence requires one ordered window and exact denial,
no second callback, CPU exception, continued boot, reset or stopped VM. The new
independent CI lane is required by the versioned branch-protection contract.
Exact executed commits/results are in [VERIFICATION.md](VERIFICATION.md).

## Immutable boot images

`kernel::boot_image::ImageSlot` replaces both raw image address/length pairs.
Only immutable `&'static [u8]` inputs can be published. A single atomic claimant
writes the length, then releases the original pointer; an acquiring reader sees
both fields from the same slice. The claimant never resets, so neither replacement
nor a competing publisher can alter a published image. Readers never wait: an
incomplete publication remains unavailable. Pointer provenance is preserved through
`AtomicPtr`, with one documented shared-slice reconstruction and no integer casts
or new unsafe `Send`/`Sync` implementation.

Both INIT and shell registration validate the complete native plan before
publication and reject a second registration. Boot rejects an invalid or already
registered shell before launching processes. Each launch still validates admission
and retains its existing mapping/cleanup checks. The interface does not grant
executable authority or expand the accepted image layout. Original initrd storage
must remain immutable and live throughout the boot, as required by the loader's
handoff; this is not a DMA/IOMMU guarantee.

Five host tests cover absence, original slice identity, replacement denial, empty
publication and competing publishers with different slice lengths. A compile-fail
doctest rejects temporary input. These tests are selected for strict-provenance
Miri; the concurrent test exercises its recorded schedule, not every possible
interleaving. This narrows F4.1/F4.2 without closing the wider mutable-state audit.

## CPU-local address-space bookkeeping

`kernel::cpu_paging::CpuPaging` replaces the kernel-root, active-root and sealed-map
raw globals. It contains atomic integer metadata and returns owned root copies;
there are no raw mutable references, unsafe operations or new Send/Sync impls.
A root value from this object grants no allocation, page-table or mapping authority.
The paging adapter still checks the private live root grant before activation.

The permanent root is published once after its exact CR3 readback. During
bootstrap only that root can be active, and permission/guard APIs require the
bootstrap phase. Sealing requires the permanent root active and its hardware
observation matching. The phase never reopens; private-root creation requires
sealed supervisor mappings. Invalid, repeated or mismatched operations preserve
the previous metadata. Readers do not wait for an interrupted initial publisher.

The admitted BSP masks local interrupts across admission, MOV CR3, readback and
active-root publication. A failed post-switch observation reports
`CPU_LOCAL_ROOT_REJECTED reason=hardware-mismatch policy=halt` and halts with IF
clear. It cannot safely guess a root, dispatch, restore interrupts, reclaim frames
or promise hardware rollback. Initialization/sealing mismatch also halts before
runtime admission. Existing local TLB-retirement and ownership checks remain
necessary; atomics do not implement SMP synchronization or shootdown.

Seven host tests exercise phase admission, malformed/unobserved roots, permanent
root replacement denial, bootstrap/private separation, irreversible sealing,
repeated switches, mismatch preservation and competing initial publishers.
They are selected for pinned Miri; simulated observations are metadata-policy
evidence, not privileged CPU execution or exhaustive interleaving exploration.
The full memory translation probe separately performs actual CR3 switches and
same-address reads across roots/reuse, followed by reclamation.

`python3 tools/test_cpu_paging.py` archives clean source and changes only the
observation supplied after a real distinct private-root activation. The production
MMU operation, metadata validator, reporter and entry guards remain intact. It
requires matching actual/target CR3, the declared corrupted sample, the previous
root and one exact ordered refusal; any fault, continued dispatch, reset, exit,
paused VM, duplicate or malformed proof fails. QMP is subscribed before starting
the VM and records final running status after refusal. Success/failure hashes,
serial, command and QMP wire evidence remain in `build/cpu-paging-evidence/`.
This fixture proves software refusal of a falsified sample, not an actual MMU
failure or complete hardware qualification. The wider F4.2/F5 audit remains open.

## BSP runtime record

`kernel::cpu_local::CpuLocal<P>` groups the process publication slot, paging
metadata, execution-scope tracker and interrupt-local clock/counters. The binary's
private `cpu::BSP` is the single runtime selection point. Existing adapter names
are references to its fields, so masking, borrow refusal, root admission and
entry behavior remain at their existing boundaries. Validation-only masked-work
samples also belong to this record. No new unsafe operation or Send/Sync
implementation is introduced by the record. Its public fields retain their
individual contracts; record construction does not grant CPU or hardware access.

`CpuScheduler<N>` is the owned scheduler companion in `ProcessManager`. It groups
dispatch and socket-wakeup cursors, returning bounded owned scan snapshots. It
does not publish the manager's movable process array, retain references to it or
grant process/handle authority. Keeping it inline preserves fresh cursors for
each validation manager. Ordinary IRQs never borrow scheduler state; selection
and process cleanup remain coordinator work. Invalid indices preserve ordering.

Unsafe review for this slice:

- Production pointer dereferences, assembly, entry exclusion and callback
  lifetimes are unchanged. Adapter aliases now point into permanent BSP storage;
  they still require one admitted CPU and their existing IF/borrow checks.
- The new host publication test uses stationary local process storage on one
  thread and suspends owner access until the publication guard retires. Nested
  denial callbacks never dereference a second pointer.
- The allocation fixture releases only its unpublished, unpinned kernel grant.
  The checked unsafe inventory adds one host-test block and no production unsafe
  site; updating its hashes/locations does not close the wider caller audit.

Exactly one CPU still passes BSP admission. There is no CPU index, AP accessor,
startup path, shared run queue or cross-CPU retirement implementation. The
[October 21 architecture companion](#october-21-architecture-boundary-and-delivery-evidence)
now supplies the remaining GDT/TSS, stack and assembly ownership boundary. Device/protocol objects
remain owned by their coordinators rather than being copied into the CPU record.

The host integration tests in `cpu_local_tests.rs` compose production policy
objects under deterministic schedules. They exercise allocation exhaustion and
release, context/root changes, reentry denial, cancellation/stale identity and
device completion ownership. These are synchronous host schedules, not actual
interrupt delivery, MMU execution or DMA. The `delayed-allocation` IRQ-guard
fixture separately holds IF clear across real allocation/release and nested
masking, checks ownership and exact reclamation, then requires real PIT progress
after restoring IF. A fixed masked spin delays service; it does not measure an
exact pending edge or establish a latency bound. Nested hardware entry retains
the existing fatal containment policy, rather than becoming recoverable service.

Reproduce with `cargo test -p kernel --lib cpu_local`,
`python3 -m unittest discover -s tools -p test_irq_guards_harness.py` and, from
clean committed source, `python3 tools/test_irq_guards.py --case delayed-allocation`.
The latter retains source/fixture/image hashes, serial and live QMP evidence in
`build/irq-guards-evidence/`. These initial results preceded the retained October 21 context/device schedules
and architecture conversion below. Complete latency budgets remain F5.2.

Local evidence on clean `6883a97` (implementation `61128ba`, 2026-10-19):

- `cargo xtask test` passed, including 428 kernel tests, 59 xtask tests,
  validation/network/SDK/memory/protection fixtures and normal/release/recovery
  boots. Full output is `build/f53-percpu-evidence/xtask-test-followup.log`;
  the normal and validation evidence directories retain per-boot manifests.
- Five CPU-local tests passed with strict-provenance Miri on pinned
  `nightly-2026-09-21`, seed 1. All 196 Python tests passed. Logs are retained in
  `build/f53-percpu-evidence/` with the tested commit in their names.
- The delayed-allocation fixture passed in
  `build/irq-guards-evidence/1792373353397522000/delayed-allocation/`: two IF
  phases, 64 allocations, 2,000,000 fixed masked spins, zero serviced masked
  PIT IRQs, three subsequent PIT IRQs and all ownership/cleanup flags true.
  This is one bounded schedule, not a latency bound or proof of an exact pending
  PIT edge. The manifest records the matching `genos-q35-tcg-v4` profile,
  Rust 1.97.0, QEMU 11.1.2, firmware and fixture/image hashes, serial and QMP.
- Four-vCPU BSP admission, real nested IRQ page-fault containment, syscall
  reentrant-borrow denial and falsified CR3-observation refusal passed. Their
  campaigns are `build/bsp-evidence/1792373374787553000/quad/`,
  `build/fault-containment-evidence/1792373387616732000/irq-pf/`,
  `build/fault-containment-evidence/1792373422250315000/syscall-borrow/` and
  `build/cpu-paging-evidence/1792373399832815000/`.

The first `61128ba` campaign failed an xtask source-wiring assertion naming the
old scheduler field and the new fixture's incorrect buffer address-lookup
expectation. `6883a97` updates the wiring assertion to the new wait cursor path
and requires buffer address lookup to stay denied while the sealed token is live.
Both failed logs and the failed IRQ manifest remain retained. An additional
`cargo clippy -p kernel --lib --tests -- -D warnings` attempt reports the existing
`drop_non_drop` lint in `permanent_dma.rs:102`; that test is unchanged by this
slice. Standard library and validation/release binary Clippy checks pass.

Rollback restores the earlier independent runtime statics and two scheduler
cursors with the complete prior kernel image. No userspace ABI, persistent format
or reference CPU-count policy changes; there is no live state migration.

## F5.3 and F5.4 acceptance checklists

F5.3 and F5.4 are **Implemented, local evidence** for the one admitted BSP
and the finite schedules in the map below. The October 27 campaign retains the
merged dynamic-TX delivery/reset proof that the earlier rerun discarded.
The October 21 criterion map extends the October 20 allocation/cancellation
proofs with architecture ownership and actual pending-PIT/device schedules.

| F5.3 criterion | Status and evidence |
| --- | --- |
| Current process behind scoped CPU-local publication | Implemented: `cpu::BSP.current_process`, Process-rank admission and `ContextSlot`; five fresh `cpu_local` tests, real preemption/retirement in the cancellation case below, reentry/invalid-frame fixtures in the [F5.1 proof map](IRQ_GUARDS.md#october-20-retained-close-out) |
| Address-space and scheduler-local state | Implemented: `CpuPaging` and the manager-owned `CpuScheduler`; fresh host context/root/cursor tests and real kernel-root retirement/reclamation in both caller IF states below |
| Interrupt/execution-local state | Implemented: `InterruptLocal`, clock and execution ranks in the BSP record; seven fresh rank tests and ten retained real IRQ-guard fixtures |
| Exactly one active CPU | Unchanged irreversible `BootClaim`; the fresh [four-vCPU boot](evidence/f5/quad/manifest.json) admits one BSP. Architecture storage is selected only after that claim; no AP selector/path exists |
| Complete architecture entry/return boundary and caller audit | Implemented: `cpu::BSP_ARCH`, shared checked layouts/assembly offsets, isolated IDT page, seven aligned guarded stacks, active-last entry release and clearing of all four return pointers. Two layout/retirement host tests, [table refusals](evidence/f5/tables/gdt-repeat/manifest.json), [128 context cycles](evidence/f5/context/context/manifest.json), fresh nested entry and retirement-barrier proofs; complete caller table below |

| F5.4 criterion | Status and evidence |
| --- | --- |
| Delayed allocation with nested IF preservation and exact ownership/reclamation | Implemented bounded schedule: [64-allocation real-PIT case](evidence/f5/guards/delayed-allocation/manifest.json) and [allocator-borrow pending keyboard byte](evidence/f5/memory/irq-deferred/manifest.json); host tests cover exhaustion/stale release |
| Real context preemption, root retirement and publication cleanup | Implemented bounded schedule: [cancellation case](evidence/f5/cancellation/cancellation/manifest.json) captures one real preemption per IF phase, checks kernel CR3 metadata, empty current-process slot, restored caller IF and exact frame baseline; invalid-frame cleanup is separately retained |
| Delayed request cancellation, stale completion and forward progress | Implemented bounded schedule: the same case exercises 3 protocols × shutdown/close/kill × before/after cleanup × 2 IF states = **36** nested masking schedules. It preserves production forged/stale authority rejection and slot-reuse checks; PIT must advance after every release and all frames/processes return to baseline |
| Nested hardware entry containment | Implemented terminal policy only: real IRQ #PF/NMI/#MC, same-IST #PF and syscall reentry proofs in the [F5.1 map](IRQ_GUARDS.md#october-20-retained-close-out). Recoverable arbitrary nesting is not the admitted policy |
| Adversarial context publication/CR3-switch/retirement windows | Implemented bounded schedule: [128 contexts](evidence/f5/context/context/manifest.json), 64 per caller IF state, eight windows per slice. Actual CR3 and slot state are checked while a real PIT request is pending, including both post-MOV-CR3/pre-metadata windows; no IRQ service while masked. Every context preempts, retires all return pointers and reclaims ten frames |
| Actual device completion during delayed/nested delivery | Historical source-specific proof for permanent VirtIO DMA: [128 real used-ring completions](evidence/f5/device/device/manifest.json), 64 per IF state, nested masking, Busy denial and subsequent PIT/MSI-X progress. A 129th hardware completion is cancelled before software retirement, quarantined and reset; stale retirement/republication is denied and the permanent claim remains owned over sixteen retries. Current merged path: [retained dynamic-TX campaign](evidence/f5/device-dynamic/device/manifest.json) proves the same hardware-delivery schedule with one pinned TX page, exact one-frame reclamation after observed reset, cleared descriptor and unchanged frame count/available index over sixteen post-reset retries. Queue/RX DMA stays retained; the old archive remains historical |

Run `python3 tools/test_irq_cancellation.py` from clean committed source. The
archived fixture adds only scheduling hooks in main, userspace and the existing
`socket_request_probe` validation module. It does not replace IRQ entry, process
publication, root switching, socket authority, cleanup or reclamation logic.
The helper samples initial PIT count only after masking, checks no serviced
tick within the nested scope, restores caller IF, temporarily permits service
for the IF-clear phase, then restores that phase's original IF. A fixed spin
does not establish an exact pending PIT edge or any latency bound. All waits
have fixed iteration limits; exhaustion fails the fixture.

On clean `c7ae40b`, both phases passed with one real preemption each, **49** and
**20** delivered PIT ticks respectively, 18 cancellation schedules per phase,
zero serviced masked ticks, stale completions denied and exact reclamation.
Raw build/serial/QEMU/QMP/fixture evidence and hashes are tracked under
[`evidence/f5/cancellation/cancellation/`](evidence/f5/cancellation/cancellation/).
The manifest identifies the exact source, image, firmware and matching reference
profile. `python3 tools/retain_f5_evidence.py --verify` replays it with the 22
F5.1 cases. Four harness tests reject missing/duplicate/reordered proofs, absent
preemption/PIT progress, wrong roots/IF/cleanup and guard-policy substitutions.
The [close-out index](F5_CLOSE_OUT_EVIDENCE.json) retains the exact source/profile,
targeted proofs and full-suite results. Full-span masked duration remains F5.2;
no external hardware/reviewer/time dependency is claimed for that engineering gap.

## October 21 architecture boundary and delivery evidence

`cpu::BSP` selects the Rust runtime record and `cpu::BSP_ARCH` selects its permanent
architecture companion. `arch::Architecture` owns IDT/GDT/TSS, the boot stack and
six auxiliary stacks, the stack-guard readiness flag, `EntryState` and `ReturnState`.
`BootClaim` deliberately remains the pre-selection admission authority: rejected
entrants never use either companion. This is a single admitted CPU interface;
no GS/swapgs, CPU-index selection, AP execution or shared scheduler is introduced.

The IDT is the first complete aligned 4096-byte field. Compile-time assertions
keep every mutable field outside that page and all stack allocations page-aligned.
Page sealing still uses the original IDT boundary. Packed TSS writes remain raw
and unaligned; the irreversible `PermanentDma` claims still precede descriptor
publication. No whole-record Rust reference may cover live stacks or CPU-written
backing. The three permanent shared aliases cover only the disjoint atomic flag
and GDT/TSS claim wrappers, whose hardware storage remains inside `UnsafeCell`.

| Caller / fields | Ownership and retirement audit | Retained local evidence |
| --- | --- | --- |
| `claim_boot_cpu`, `enter_boot_stack`, `stack_regions`, guard installation/usage | Admission precedes stack use; naked entry computes a checked record offset; region snapshots expose addresses, never stack references | [Four-vCPU boot](evidence/f5/quad/manifest.json), full-suite stack protection probes; compile-time seven-stack geometry assertions |
| `arch::init`, `init_gdt`, `idt_address` | One table-init phase, IF clear, raw table/TSS writes; permanent GDT/TSS claims cannot reopen; isolated IDT seals after publication | [Repeated GDT](evidence/f5/tables/gdt-repeat/manifest.json), [preclaimed TSS](evidence/f5/tables/tss-preclaimed/manifest.json), [IF-set refusal](evidence/f5/tables/if-enabled/manifest.json) |
| `genos_entry_claim/release` and terminal assembly | `sym BSP_ARCH` plus Rust `offset_of!` constants select config/parent/active; five original tops restore before active clears last; terminal nesting never enters Rust | Fresh [IRQ #PF](evidence/f5/entry/irq-pf/manifest.json), [IRQ NMI](evidence/f5/entry/irq-nmi/manifest.json), [NMI after active-last retirement](evidence/f5/entry/ist-release-unowned/manifest.json) with actual QMP register observation |
| `run_slice`, enter/save/restore/leave user assembly | The publication's original process pointer owns xstate/selectors; assembly access is outside Rust borrows. Leave saves RSP/RIP in caller-saved registers, clears **all four** pointers while masked, then transfers control | Two `cpu_entry` layout/negative-retirement tests and [128 real context/reclamation cycles](evidence/f5/context/context/manifest.json) |
| `arch::entry_retired` | Validation-only raw owned snapshot after coordinator return, IF clear; all four words and entry-active must be zero | The same context fixture checks retirement before every reclaim |
| Current process / paging / scheduler / interrupt adapters | Existing rank/borrow/CR3 readback and coordinator ownership remain; no adapter grants SMP access | 22 `cpu_` tests in [host log](evidence/f5/close-out-host.log), [fresh 36-schedule cancellation campaign](evidence/f5/retirement/cancellation/manifest.json) and the inherited guard map |

The context fixture checks these eight windows: before process publication;
after publication; after the private MOV CR3 but before metadata publication;
after private-root publication; after trampoline return; after kernel MOV CR3
but before metadata publication; after kernel-root publication while the process
is still published; and after unpublication before IF restoration. The PIC IRR
must report a pending IRQ0 at every check. Several adjacent windows can observe
the **same** pending edge; this is 1024 checked windows over 128 slices, not 1024
independent deliveries. No hook enables IRQs while a root/publication transition
is live. Every context then has a real user preemption and post-retirement PIT
progress. Internal trampoline pointer stores are audited, not independently
interrupted at every instruction; existing fatal nesting remains the policy.

The archived device fixture never forges a used-ring entry. On its recorded
source, it observes real VirtIO DMA
advancing the used index while both PIT service and MSI-X epoch remain unchanged
under nested masking. Production `TxQueue::complete` retires each of 128 normal
publications; every release must progress both PIT and MSI-X. After a 129th actual
completion, terminal cancellation quarantines the queue before retirement and
performs the production reset/readback. Sixteen later transmit/reset attempts
must preserve the DMA claim, available index and buffer. That recorded source
used permanent DMA storage with no allocator pin to release or reclaim on reset.
The merged driver retains permanent queue/RX storage but pins a dynamic TX page
and releases that page only after observed terminal reset; see the
[dynamic TX evidence](evidence/f3-device/README.md). The merged delayed-completion/reset schedule passed on `98ed382`; see
[merge validation](#october-21-ce-merge-validation). The historical F5 archive
does not prove dynamic TX retirement, physical DMA or recoverable device reset.

Reproduce from clean committed source with `python3 tools/test_irq_context.py`,
`python3 tools/test_irq_device.py`, `python3 tools/test_irq_cancellation.py`,
`python3 tools/test_arch_table_access.py`, `python3 tools/test_bsp.py --case quad`
and the three `test_fault_containment.py --case` values in the table.
`python3 tools/retain_f5_evidence.py --verify` hashes and replays all 35 retained
IRQ proofs, independently of regenerable `target/` and `build/` output. The
four-vCPU boot has its original manifest, serial, command, fixture and build log
retained separately; the index records every hash.

Unsafe review records four additional Rust unsafe sites: three disjoint permanent
field aliases and one validation-only quiescent snapshot. It removes eight
independent mutable statics and the assembly-config extern declaration. Assembly
uses shared layout offsets; no new unsafe trait/Send/Sync implementation exists.
The updated lexical inventory records this source change without claiming a
whole-kernel semantic proof. Rollback restores the matched prior kernel image
and its storage/layout/assembly together; no live CPU state is transferable.
Userspace ABI and persistent formats are unchanged.

### Full-suite result and environment boundary

The mandated `cargo xtask test` was run twice after clean commits (`ef89e6c`
and `0400bc8`). Both passed 612 kernel and 103 xtask host tests. The first stopped
at the unchanged 60-second held-serial deadline: readiness at 49,512 ms left less
than the required 12-second hold. The retry passed that phase (33,344 ms readiness,
46,682 ms completion), then stopped at the unchanged 30-second serial-input
startup deadline. A subsequent full-run preflight could not bind host TCP 18080;
no other process was stopped. The [index](F5_CLOSE_OUT_EVIDENCE.json) and tracked
raw failed logs/manifests retain each outcome. No test or budget was removed,
skipped or increased.

An [isolated baseline comparison](evidence/f5/baseline-comparison/comparison.json)
built original `9c0bdae` with only an added xtask command routing to the existing
serial-input test. It then booted the baseline and the actual `0400bc8` image
sequentially, with identical initial data bytes and the unchanged 30-second
policy. Both failed before readiness/challenge. Host load rose from 11.54 to
32.31 during baseline and to 41.84 during current on ten logical CPUs. This
reproduces the failure on unchanged source; varying load prevents a relative
performance conclusion. The full suite remains **not passed** on this host.
The commits are retained under the requested environmental-failure exception;
a complete rerun needs host capacity for the existing wall-clock budgets and
exclusive TCP 18080. F5.3/F5.4 checkboxes identify their retained local contracts,
not an all-green full suite or release promotion.

All 354 Python tests pass after registering four pre-existing network/growth
test files in the wiring audit, including the feature-gated production growth
module. Strict library, validation-binary and release-binary Clippy passed;
formatting, dependency directions, Markdown links and the refreshed lexical
inventory also pass. F5.2's complete-span and combined-workload criteria remain
local engineering work, independently of the full-suite host constraint.


### October 21 CE merge validation

Merged source `98ed382` preserves the target branch's dynamic TX ownership and
CE's architecture companion, return retirement and sampled budgets. Fixture
anchors now select normal network initialization uniquely despite the separate
memory-fault initialization path. The device fixture checks permanent queue
ownership alongside dynamic TX reclamation and cleared descriptors; its parser
continues to replay the historical permanent-TX records.

The following checks passed on that merged source:

- `cargo test --workspace --locked`, including 618 kernel and 103 xtask tests.
- `python3 -m unittest discover -s tools`: 355 tests.
- `cargo xtask build-test` and `cargo clippy -p kernel --lib --locked -- -D warnings`.
- `python3 tools/test_irq_device.py`: 128 actual completions, terminal reset,
  one TX frame reclaimed, empty descriptor and sixteen denied stale retries.
- `python3 tools/test_irq_context.py`: 128 contexts with pending-PIT windows,
  CR3 readback, pointer retirement, IF preservation and frame reclamation.
- `python3 tools/test_irq_budget.py --case normal`: sampled callback caps pass.
- Formatting, dependency directions, lexical inventory and replay of all 35
  retained F5 proofs pass. The checklist audits at 71/100, with 47/60 foundations.

These fresh VM runs used clean committed source and unchanged fixture deadlines.
Their transient build/log output was discarded after validation; the existing
tracked historical proofs remain intact. This targeted run does not replace
an uninterrupted `cargo xtask test` pass or close F5.2. An additional Clippy run
including `--tests` reports twelve `drop_non_drop` errors in the unchanged
`storage_device_tests.rs` and `device_reset_schedule_tests.rs`; those files are
identical to the pre-merge target and were not changed here.

## October 27 retained dynamic TX delivery and reset

Clean source `65ee9e1` passed `python3 tools/test_irq_device.py` on
`genos-q35-tcg-v4` (ARM macOS host, x86_64 TCG). The
[manifest](evidence/f5/device-dynamic/device/manifest.json) retains source archive,
fixture, image, firmware and profile hashes with raw build, serial and live QMP
records. Both IF phases completed 64 real used-ring completions and delivered
64 PIT ticks; every release also advanced MSI-X readiness. Nested scopes kept
PIT service and the MSI-X epoch unchanged until release. Every normal completion
preserved the same dynamic TX address and exact allocated-frame baseline.

A 129th hardware completion was cancelled under nested masking before software
retirement. The production terminal reset/readback reclaimed exactly one TX page
and cleared its descriptor. A stale completion was denied. Sixteen later
transmit/reset attempts neither republished descriptors nor released another
frame; permanent queue/RX DMA remained claimed and PIT subsequently progressed.
No used-ring writes were synthesized and no reclaimed TX bytes were read.

`retain_f5_evidence.py` preserves the original permanent-TX campaign and requires
a separate `device-dynamic` proof. The live validator refuses legacy results;
only explicit historical replay accepts them. Missing/truncated/changed raw
artifacts, forged cleanup/progress and a hash-consistent legacy substitution
fail host regressions. `cargo xtask test` now runs the live dynamic fixture,
its parser tests and all retained-proof replay checks.

This closes F5.4's listed finite BSP schedules. Recoverable arbitrary nested
entry is outside the terminal nesting policy. Arbitrary interleavings, physical
DMA, recoverable device restart and sustained/full-span latency are unqualified;
F5.2 remains Partial.

The complete locked `cargo xtask test` passed on clean `b1e7ffa`, including the
live dynamic-device, normal syscall-cap and exceeded-cap gates. The
[retained result](evidence/f5/october-27-full/result.json) identifies source and
checksums; its compressed raw-evidence archive includes full-suite serial/QMP,
fixtures and manifests with an internal SHA-256 index. All 48 protection cases
passed across four CPU profiles. Validation/normal kernel and xtask strict Clippy
also passed. F5.2's complete-span and mixed-workload gaps remain unchanged.
