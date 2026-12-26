# Interrupt-shared state and sampled masked work

This records the F5.1 interrupt-shared-state audit and the partial F5.2 latency
work for the one admitted BSP. The [October 20 campaign](#october-20-retained-close-out)
replaces unavailable historical artifacts with tracked raw proofs. Qualification is specific to this policy;
it does not qualify SMP or every unsafe boundary.

## Context and order

`ExecutionState` tracks ordinary coordinator scope ranks and ordinary IRQ ranks
in separate atomic bit sets. Every returning hardware IRQ callback (timer, PS/2,
MSI-X and unexpected PIC) enters `arch::with_irq_context` with IF clear and retires
that context before returning to assembly. A nested callback or IF-set entry
halts with `EXECUTION_CONTEXT_REJECTED policy=halt`. The existing assembly entry
guard still owns actual nested/emergency entry containment; the new record does
not replace it. Syscalls and synchronous exceptions are not ordinary IRQ scopes.
NMI, machine check and terminal assembly must never call these Rust adapters.

Before their existing cell/slot borrows, the six state adapters check:

| Scope rank | Ordinary coordinator | Ordinary IRQ | Required IF |
| --- | --- | --- | --- |
| Process (0) | Allowed | Allowed | Clear |
| Network (1) | Allowed | Refused | Preserved |
| Storage (2) | Allowed | Refused | Preserved |
| Memory (3) | Allowed | Refused | Clear |
| Input (4) | Allowed | Allowed | Clear |
| Clock (5) | Allowed | Allowed | Clear |

Nested ranks must strictly increase within the current context. Repeated or
inverse ranks fail before invoking the callback or borrowing subsystem state,
using the existing subsystem `*_ACCESS_REJECTED policy=halt` marker. Context
checks run in normal as well as debug/validation builds. Process precedes all
subsystem ranks. The private current-process adapter checks this rank before its
slot borrow, including syscall, fault and timer callbacks. The IRQ rank set does
not inherit an interrupted coordinator's held network/storage ranks. Masking
prevents ordinary IRQ delivery during process/memory/input/clock coordinator borrows;
the cell/slot reentry checks remain a second refusal boundary.

Admission makes one compare/exchange attempt and never retries or waits for a
holder. Private RAII guards clear only their own bits on return, including host
unwinding. These are policy assertions, not value locks: the existing ownership,
non-escaping callbacks, IF restoration, BSP admission and emergency exclusions
remain necessary. The tracker cannot enforce its hardware caller's `masked`
sample, forbid arbitrary raw STI or make cross-CPU callbacks safe. No new unsafe
constructs or lock allocation are introduced.

## Timer coordinator work

Successful preemption saves the fixed-size frame and increments the process's
kernel counter in the IRQ callback. After the trampoline restores the kernel
root and clears the current-process publication, `run_slice` restores prior IF,
validates/copies the counter into the user's mapping, and emits first-preemption
tracing. The copy resolves all authority before writing; failure marks the same
process faulted and its existing owner later reclaims it. There is no allocation,
page-table walk or successful-preemption UART trace in the timer callback.
Invalid timer frames now publish the captured context, a Fault event and one
pending flag. The nonlocal exit prevents a second timer capture for that slice.
After root restoration, unpublication and caller IF restoration, the coordinator
consumes the flag exactly once, emits the existing rejection/termination records
and performs fault accounting. No ordinary returning IRQ path polls the UART.
Fatal invariant refusal still reports and halts; it has no returning-work budget.

Deferred heap map/unmap transactions also begin after caller IF restoration.
The per-page paging adapters retain their own masking and ownership checks. An
IF-clear caller remains clear; no transaction unconditionally enables IRQs.

PS/2 IRQs still consume at most one ready byte, coordinator polling at most eight.
MSI-X still publishes atomic readiness and acknowledges the APIC. Descriptor
validation, copying and protocol mutation remain network coordinator work.

## Measurement boundary

Validation builds instrument `arch::without_interrupts`. An outer scope entered
with IF set records a timestamp after CLI, retires nested callbacks, then samples
TSC again before updating count/maximum and restoring IF. Nested scopes and IRQ
callbacks entered with IF clear do not add samples. The maximum is a sampled
callback interval in TSC cycles, excluding timestamp/recorder overhead and the
recorder tail before STI. It is not a complete CLI-to-STI or interrupt delivery
latency. Explicit CLI spans, Ring 3 entry/return, interrupt gates and boot-time
IF-clear work are outside this instrument. Release images omit these counters.

`arch::masked_latency(reset)` requires IF clear and is used outside measured
scopes. The workload fixture resets counters, then performs 128 allocation/free
cycles and 128 outer scopes containing nested input/clock work, expecting exactly
384 samples. It verifies nested masking, enabled/disabled caller IF preservation,
real PIT progress and exact frame reclamation. No network device/data disk or
Ring 3 task runs in this workload. The separate preemption fixture tests the
Ring 3 failure path. TSC cycles under TCG are diagnostic samples, not physical
hardware time; there is no inferred microsecond conversion or frozen budget.

## Verification and remaining work

Seven host policy tests cover all 36 rank pairs, full rank capacity, every scope's
IF/context policy, nested-IRQ refusal, interrupted-owner preservation, unwind
cleanup and repeated reuse. Host network/storage state-machine tests substitute
CPU adapters and do not count as hardware-entry evidence.

Run `cargo test -p kernel --lib execution_state` and
`python3 -m unittest discover -s tools -p test_irq_guards_harness.py`.
`python3 tools/test_irq_guards.py` requires clean committed source, builds archived
fixtures, and retains source/fixture/image hashes, tool/profile metadata, serial
logs and live QMP evidence under `build/irq-guards-evidence/`. The software calls
inside actual PIT delivery deliberately request forbidden network/storage/memory
access; another fixture requests a rank inversion through the clock adapter.
No fixture replaces the production guards, cells, masking or interrupt entry.

On clean `7afc04d` (implementation `9085967`), all six cases passed:

| Case | Observed result |
| --- | --- |
| `irq-network`, `irq-storage`, `irq-memory` | Real PIT callback refused the requested subsystem scope before state access |
| `rank-inversion` | Clock callback refused entry to network scope |
| `workload` | 384 sampled intervals, maximum **3,472,000 TSC cycles**, three additional PIT ticks, both IF states preserved, nested masking and exact reclamation |
| `preempt-copy-failure` | Real timer preemption, rejected invalid user-copy address, vector-13 software process termination, all ten process frames reclaimed and prior IF restored |

The campaign is retained at `build/irq-guards-evidence/1792366749736305000/`,
including fixture/image hashes and raw serial/QMP records. It used Rust 1.97.0,
validation dev builds, QEMU 11.1.2, `genos-q35-tcg-v4`, one vCPU, 512 MiB,
`qemu64-v1,smep=on,smap=on` and `tcg,thread=single`; the manifest records matching
profile/firmware hashes. This is one 384-interval workload run, not a statistical
upper bound or a physical-time result. No before/after performance gain is claimed.

All 348 kernel library tests and strict library/validation/release binary Clippy
checks passed during development. Seven Python harness tests reject missing,
duplicate, embedded, reordered or resumed proofs, wrong contexts, absent PIT
progress, bad accounting, false cleanup and fixture changes to the guard modules.
The existing network-reentry fixture and fallback-to-PIT clock fixture also
passed on `7afc04d`, retaining evidence in
`build/coordinator-access-evidence/1792366871533759000/` and
`build/tick-clock-evidence/1792366872553370000/` respectively.
The first campaign on `9085967` reached the correct network refusal but its new
validator rejected a legitimate nesting-readiness boot record; its failed
manifest is retained at `build/irq-guards-evidence/1792366692984949000/`.
`7afc04d` requires both exact readiness records and rejects other exception output.

The changed unsafe adapters retain their original permanent-storage, HRTB,
single-BSP, IF and emergency-exclusion obligations. Scope checks run before the
existing dereferences; the timer frame borrow and APIC EOI access are unchanged.
The pure tracker adds no unsafe constructs. The repository unsafe-inventory
check already drifts at starting commit `d9e3dae` (257 unsafe blocks versus 256
in its tracked baseline); this change still has 257. The local comparison is
retained at `build/irq-guards-audit/summary.json`. The unrelated baseline is not
refreshed, and this review does not certify the wider unsafe boundary.

## Acceptance checklist and state audit

The checklist expands every F5.1/F5.2 requirement and their previously listed
remaining criteria. A checked row requires the named retained local proof;
configuration of a CI job alone is insufficient. The inherited campaigns above
and the linked subsystem documents retain historical source identities. The
close-out campaigns below originally claimed to qualify the changed adapters.
The [post-merge availability audit](#post-merge-evidence-availability-audit)
could not recover their cited raw artifacts. The October 20 rerun now supplies
the [criterion-to-proof map](#october-20-retained-close-out) for every checked
F5.1 row below. F5.1 is **Implemented, local evidence**; F5.2 remains **Partial**.
Earlier build-directory paths and measurements remain historical reports.

### F5.1

- [x] **Guard every interrupt-shared object:** the inventory below maps every
  current entry-reachable mutable object to its owner/exclusion and tests.
  Ten passing IRQ-guard fixtures, input/allocator delay and startup-admission
  campaigns are mapped to tracked raw files in the October 20 criterion table.
- [x] **Assert permitted execution context:** Process plus all five subsystem
  adapters check before borrowing. Seven `execution_state` tests cover every
  scope's IF/IRQ permissions; three actual PIT denial fixtures pass.
- [x] **Assert lock order in debug/validation:** all 36 rank pairs, six-rank
  capacity, cleanup and real clock → Process/network refusals pass. Checks also
  run in release. See `process-rank-inversion` and `rank-inversion` manifests.
- [x] **No handler waits for an interrupted holder:** the audited paths make one
  admission attempt or fixed atomic/port operations. `ExecutionState`,
  `ScopedCell` and `ContextSlot` refuse before dereference. Real QMP input and
  allocator fixtures require a pending byte during the borrow and exactly one
  delivered event after release; both pass without replacing production guards.
- [x] **Emergency assembly/TSS mutation:** six current-production-source nested
  IRQ/NMI/#MC, same-IST, syscall reentry and UART exhaustion fixtures pass under
  the ownership rules below. [Entry guard](FAULT_CONTAINMENT.md) and
  [ADR-0014](adr/0014-terminal-entry-ownership.md) define terminal nesting,
  partial claim/release windows and no recovery. Recoverable arbitrary nesting
  and complete diagnostics at every failing assembly instruction are excluded.
- [x] **Delayed/nested cleanup:** delayed allocation/input, syscall reentry and
  real timer-fault reclamation pass. Pure policy unwind/capacity tests complement
  hardware entry; neither substitutes for the other.

| State reachable from entry | Protection and owner | Evidence boundary |
| --- | --- | --- |
| `Clock`, logical/raw ticks and IRQ counts in `cpu::BSP.interrupts` | Clock rank, masked `ScopedCell`; diagnostic counts are atomics | Tick-clock and IRQ-guard fixtures; nested IF preservation |
| PS/2 decoder, mouse packet, pointer/bounds and fixed event queue | Input rank, masked `ScopedCell`; every observation uses the same adapter | Input QMP delayed-byte fixture; overflow/drop host tests |
| Published `UserProcess`, captured frame and pending timer fault | Process rank, masked `ContextSlot`, stationary owner suspended until root retirement/unpublication | Scope/cell/slot tests, real syscall reentry, invalid timer cleanup in both IF states |
| Process xstate/selectors and trampoline return pointers | Assembly pointers derive from that same stationary process; read/write outside Rust borrow, IF clear outside Ring 3; xstate/selector pointers cleared on exit, dormant return RSP/RIP used only by the active trampoline | CPU-state preemption/isolation and entry/return fixtures; no IRQ calls the coordinator |
| Kernel/active root metadata | Atomic `CpuPaging`; switches masked and published only after hardware readback; IRQ only reads active-root value | CPU paging tests and mismatched-readback refusal |
| VirtIO readiness/epoch and device IRQ statistics | Atomic publish/load only; MSI-X never borrows DMA rings or protocol/driver state | Existing deterministic network matrix and source call graph |
| PIC command/mask ports and APIC EOI | Sole admitted BSP; fixed port/register operations with IF clear; PIC init admitted once; no borrowed value or lock | Admission, unexpected-PIC policy tests and normal/network boots |
| GDT/IDT, TSS configuration, guarded stack storage | One boot writer before publication; IDT sealed; hardware/assembly owns live stack bytes, no ordinary Rust stack-buffer references | Admission and stack guards; existing frame/config layout tests |
| Five live TSS IST slots; `genos_entry_active/parent/config` | Config written once before LIDT. Assembly claims active before Rust, redirects five slots, restores five tops before clearing active last. Nested entry never borrows Rust state and halts | Real IRQ #PF/NMI/#MC and same-IST tests; terminal UART exhaustion |
| Execution ranks and validation latency counters | Atomic metadata in BSP record; non-waiting scope guards; `irq_latency` reads/resets require IF clear outside IRQ; masked callback metric requires IF clear | Full rank capacity/unwind tests; real callback samples |
| Memory, network, storage and coordinator-owned scheduler/VFS/device objects | Memory masked; network/storage scopes refuse ordinary IRQ access. No ordinary IRQ reaches scheduler/VFS/protocol/DMA mutation; those actions remain coordinator owned | Denied-scope PIT fixtures, adapter host tests and full system matrix |
| UART | No shared Rust value/lock. Returning IRQ paths perform no UART I/O. Terminal diagnostics use bounded polling and never resume the interrupted writer | Invalid-timer fixture counts every attempted Rust UART byte during IRQ; terminal exhaustion fixture |

This audit follows every production callback in `interrupts.rs`, the generic
vector dispatcher, `with_current_process`, the xstate/trampoline helpers and
`entry_guard.S`. Constants/immutable tables need no runtime lock. Other Rust
mutable globals are not ordinary-IRQ reachable; syscall mutations use the
Process borrow or coordinator deferral, and synchronous/nested faults obey the
separate fatal containment contract. There is no spin lock in this call graph.
Atomics on their own do not grant access to non-atomic objects. This is an
interrupt-sharing audit, not the broader F4.4 semantic review or F5.3 per-CPU
conversion. A new entry-reachable object must update this table and its tests.

### F5.2

- [x] **Move expensive/blocking device work to coordinators:** MSI-X only publishes
  readiness/EOI; PS/2 reads at most one byte; timer success defers user-copy and
  trace. These inherited paths have the campaigns above and existing network
  matrix evidence. The new error/heap fixtures also pass in the campaign below.
- [x] **Bound ordinary IRQ callback work, including invalid-frame UART work:**
  timer rejection now copies fixed-size metadata with zero IRQ UART attempts;
  PS/2 consumes at most one byte, MSI-X publishes two atomics and EOI, unexpected
  PIC handling performs fixed port operations. The invalid-frame and containment
  exhaustion fixtures pass. Full entry/xstate/return timing remains unqualified
  under the measurement criterion below; terminal halt deliberately does not return.
- [ ] **Bound masked duration, including raw CLI/entry/IRET:** still missing.
  `run_slice` no longer masks the whole deferred heap transaction for an IF-set
  caller, but syscall dispatch/user-copy/UART and complete address-space
  validation/release still execute masked. The October 27 syscall instrument below
  measures Rust dispatch separately; assembly and complete teardown remain absent. These require measured budgets and,
  where needed, further coordinator deferral or incremental retirement.
- [ ] **Record worst observed latency under the declared complete workload:**
  the October 20 384-interval allocation/input/clock result is retained, but excludes
  raw spans and network/storage/process work. New validation-only
  `arch::irq_latency` counts returning Rust callbacks (admission through EOI and
  scope retirement), sampling TSC immediately before/after. It excludes entry
  assembly, xstate capture/restore, recorder tail and IRET/trampoline return.
  Rejected/terminal callbacks do not return a sample. It does not measure pending
  edge-to-delivery latency or supply a physical-time conversion.
- [ ] **Cover mixed storage/network/process work and adversarial delayed device
  completion/cancellation:** existing functional tests cover those subsystems,
  but no combined complete-span latency campaign is retained.
- [ ] **Derive and enforce duration budgets from evidence:** full-span budgets
  remain absent. The [October 21 sampled-callback campaign](#october-21-sampled-callback-budgets)
  adds enforced regression caps and real exceeded-cap halts for the existing
  instrument only. CLI/entry/IRET and mixed-workload limits still need their
  own complete observations and negative tests.

F5.2 remains **Partial**, with engineering work above rather than an external
hardware/reviewer/time dependency. No `Blocked:` status is invented. Completing
it requires a full-span instrument and mixed campaign on the admitted reference
VM, then measured budgets; a physical machine is only required for a physical
latency claim. The two strict TCG IRET limitations documented under F1.4 remain
separate; they are not passing evidence for either item.

## Close-out changes and reproduction

`python3 tools/test_irq_guards.py` now adds `process-rank-inversion`,
`preempt-invalid-frame` and `heap-coordinator` to the existing seven cases.
The invalid-frame fixture changes only the NT bit in a real saved timer frame,
preserving production validation, entry, guards, fault handling and reclaim.
Two separate processes run with enabled/disabled caller IF. Exact ordered
rejection/fault/reclaim records, consumed pending flags, kernel root restoration,
resource baseline, real IRQ samples and zero IRQ UART writes are mandatory.
The UART instrumentation only counts attempts; it does not suppress I/O.
The heap fixture executes real Ring 3 map-to-capacity, exhausted map, malformed
unmap and successful unmap in both IF states, then checks successful exit and
exact reclamation. Instrumentation samples IF at the actual pending-operation
boundary. No fixture changes paging, heap ownership logic or guard policy.

Unsafe review: this change adds no production unsafe construct. The existing
slot dereference is now inside Process admission, retaining its stationary
owner, single-BSP, masking and emergency exclusions. The timer's existing frame
borrow ends before nonlocal exit. The copied rejected context is never used for
IRET; the coordinator marks that process completed. Restoring IF before heap
work is valid only after kernel CR3 restoration and publication retirement;
ordinary IRQs cannot borrow its coordinator-owned process or paging mutation.
Each paging adapter still masks its own table/allocator operations. No ordinary
IRQ allocates, reclaims or walks a mutable table. No ABI/storage format changes.
Rollback requires the matched prior kernel bundle, with the previous implicit
process ordering and longer timer/heap masked work; no live-state migration.

## Close-out retained results

The original close-out report states that all ten cases in
`build/irq-guards-evidence/1792419554744769000/` pass on clean
`162f3c28779643f7888d4943feb270024c68802e` (use each manifest's full commit as the
source identity). The manifest records Rust 1.97.0, QEMU 11.1.2,
`genos-q35-tcg-v4`, one BSP, 512 MiB, validation dev profile,
`qemu64-v1,smep=on,smap=on`, `tcg,thread=single`, firmware/profile hashes and an
exact reference-environment match. Each case retains fixture/build/serial logs,
live QMP transcript, image hash and raw-artifact hashes. The campaign summary
and independently checked artifact hashes are in
`build/f5-closeout-evidence/campaign-summary.json`.

| Criterion / case | Retained local result |
| --- | --- |
| Context refusal: `irq-network`, `irq-storage`, `irq-memory` | Real PIT callback refuses before subsystem state access |
| Order: `rank-inversion`, `process-rank-inversion` | Clock → network/Process refused before callback/borrow |
| `workload` | Exactly 384 masked callback samples, maximum **1,985,000 TSC cycles**, three additional PIT IRQs, nested/IF flags true, exact frame baseline |
| `preempt-copy-failure` | Real preemption; production copy denial, fault accounting and reclamation |
| `preempt-invalid-frame` | Two caller-IF phases, two vector-13 software terminations, ten frames reclaimed per process, pending flags consumed, kernel root restored, zero IRQ UART attempts; six returning IRQ samples, maximum **146,000 TSC cycles** |
| `heap-coordinator` | Two caller-IF phases, eight actual deferred heap transactions including exhaustion and malformed unmap, expected IF at operation boundary, successful exits, exact frame baseline |
| `delayed-allocation` | 64 allocations, two million fixed masked spins, zero IRQs serviced while masked, three after release, ownership/consistency/cleanup and nested IF flags true |

These are single-workload maxima, with no physical-time conversion, confidence
interval or performance-improvement claim. No network/data-disk traffic appears
in the masked workload. The timer sample omits assembly/IRET tails and therefore
does not close masked-duration qualification.

Additional guards/emergency evidence uses clean `e2babe0` and `162f3c2`; their
four changed production Rust files are byte-identical between those commits:

| Evidence | Campaign / case |
| --- | --- |
| Nested IRQ #PF, IRQ NMI/#MC, same-IST #PF, syscall reentry | `build/fault-containment-evidence/{1792419384267584000/irq-pf,1792419411157925000/irq-nmi,1792419438409320000/irq-mce,1792419460373141000/exception-pf,1792419492405160000/syscall-borrow}/manifest.json` |
| Terminal UART budget exhaustion, two live QMP register observations | `build/fault-containment-evidence/1792419337193139000/irq-uart-exhaustion/manifest.json` |
| Real delayed keyboard byte and exact event retirement | `build/input-irq-evidence/1792419514751751000/manifest.json` |
| Delayed IRQ while allocator grant/zeroing borrow is live; scrub/release | `build/memory-access-evidence/1792419532505341000/irq-deferred/manifest.json` |
| Four startup admission refusals | `build/interrupt-admission-evidence/1792419560816899000/*/manifest.json` |

All 489 kernel library tests passed during the initial full run; all 219 Python
tests pass after restoring two inherited test-wiring entries (neighbor/fairness).
Formatting, Markdown links, lexical inventory and validation/release binary
strict Clippy pass. The inventory refresh changes source/context metadata only:
its unsafe construct identity multiset equals both the tracked prior baseline
and starting `40a46f4`, including all 294 unsafe blocks. No site is removed or
suppressed. `build/f5-closeout-evidence/unsafe-comparison.json` retains counts and
identity comparison; no wider semantic unsafe certification is claimed.

The required full command is `cargo xtask test`, run after committing the final
source. `build/f5-closeout-evidence/full-suite.json` records its exact commit,
clean-tree observation, exit status and log hash; the log is
`build/f5-closeout-evidence/xtask-closeout.log`. This is local evidence only;
there is no remote CI, integration or release-level claim.

Retained failed attempts: the first heap fixture on `e2babe0` omitted the unsafe
unmap call annotation and failed compilation, at
`build/irq-guards-evidence/1792419210271237000/heap-coordinator/`. The corrected
fixture passes above. The first full run on `e2babe0` reached the ordinary-network
boot but exceeded its unchanged 30-second window with another VM campaign
running (`build/validation-evidence/1792419454402779000/network-without-http/`).
It is failed evidence, not a qualified result; the final full run is scheduled
without competing VM jobs. The initial Python run also rejected the two inherited
wiring omissions before their restoration. All failed logs remain in
`build/f5-closeout-evidence/`; no deadline, validator or test budget was relaxed.

## Post-merge evidence availability audit

On merged HEAD `9d5fd7d`, the artifacts cited by the close-out report above are
not present locally: `build/f5-closeout-evidence/`, the ten-case IRQ campaign
`1792419554744769000`, and the listed emergency/TSS, delayed-input, allocator and
startup-admission campaign directories are absent. Their historical results and
cycle values above are reports, not independently verifiable retained evidence.
The one available IRQ campaign, `1792375174923103000/delayed-allocation`, has a
passing manifest but lacks its referenced `build.log`, `qemu.log` and `serial.log`.
It cannot replace the missing proofs.

The seven `execution_state` host tests pass on the merged source and exercise
context permissions, all rank pairs, nonwaiting admission and cleanup. They do
not establish hardware entry, emergency/TSS ownership or delayed/nested behavior.
`cargo xtask test` runs those host tests and ordinary system integration, but does
not run the specialized IRQ, containment, input, allocator or admission campaigns.
F5.1 was therefore reopened at that audit: production IRQ context/order refusals,
emergency/TSS ownership, delayed keyboard/allocator delivery, startup admission
and nested cleanup needed passing campaigns with retained raw logs and matching
hashes. The October 20 retained close-out below supplies those missing proofs.
No implementation failure is inferred solely from unavailable evidence.

## October 20 retained close-out

F5.1 is **Implemented, local evidence** for the one admitted BSP. All 22
specialized cases required by the audit above were rerun successfully. Their
raw artifacts are now tracked in [`evidence/f5/`](evidence/f5/), rather than
depending on ignored, regenerable `build/` directories. Each case retains the
original manifest, fixture patch, build/serial/QEMU logs, exact QEMU command and
QMP transcript. Input/guard/admission campaigns also retain the QMP wire records;
UART exhaustion retains the register readback. Image binaries are not retained.

| F5.1 criterion | Retained local proof |
| --- | --- |
| Every entry-reachable shared object has an exclusion/owner | The state audit above; all ten [guard cases](evidence/f5/guards/), plus the input, allocator, emergency and admission cases below |
| Context refusals occur before borrowing | Real PIT [network](evidence/f5/guards/irq-network/manifest.json), [storage](evidence/f5/guards/irq-storage/manifest.json), [memory](evidence/f5/guards/irq-memory/manifest.json) refusals; seven `execution_state` host tests |
| Lock order and finite admission | Real [Clock → Network](evidence/f5/guards/rank-inversion/manifest.json) and [Clock → Process](evidence/f5/guards/process-rank-inversion/manifest.json) refusals; all 36 rank pairs, full six-rank capacity and unwind/reuse tests |
| No IRQ waits for an interrupted owner | [Keyboard byte pending while Input is borrowed](evidence/f5/input/input/manifest.json); [keyboard IRQ deferred across allocator borrow/zeroing](evidence/f5/memory/irq-deferred/manifest.json); both require exactly one delivered event and cleanup after release |
| Emergency entry and live TSS ownership | [IRQ #PF](evidence/f5/containment/irq-pf/manifest.json), [IRQ NMI](evidence/f5/containment/irq-nmi/manifest.json), [IRQ #MC](evidence/f5/containment/irq-mce/manifest.json), [same-IST #PF](evidence/f5/containment/exception-pf/manifest.json), [syscall reentry refusal](evidence/f5/containment/syscall-borrow/manifest.json), [terminal UART exhaustion](evidence/f5/containment/irq-uart-exhaustion/manifest.json) |
| Initialization cannot republish tables/controllers | [Before architecture](evidence/f5/admission/before-arch/manifest.json), [repeat before sealing](evidence/f5/admission/repeat-before-seal/manifest.json), [repeat after sealing](evidence/f5/admission/repeat-after-seal/manifest.json), [enable before initialization](evidence/f5/admission/enable-before-init/manifest.json) |
| Delayed/nested cleanup and ownership | [Delayed allocation](evidence/f5/guards/delayed-allocation/manifest.json), [invalid timer frame](evidence/f5/guards/preempt-invalid-frame/manifest.json), [copy failure](evidence/f5/guards/preempt-copy-failure/manifest.json), [heap capacity/denial/reclaim](evidence/f5/guards/heap-coordinator/manifest.json), plus input/allocator and host unwind proofs |

Guard campaigns use clean `e9f25fd`; the cancellation and IRQ-#PF fixtures use
`c7ae40b`; the remaining emergency/input/allocator/admission campaigns use
`da5a818`. Production kernel, bootloader, ABI and userspace files are unchanged
between these commits. Each manifest supplies the complete source identity,
Rust 1.97.0, QEMU 11.1.2, matching `genos-q35-tcg-v4` profile and firmware digest,
source archive hash where provided, fixture hash and image hash. These are local
TCG results; remote integration and physical/SMP qualification are not claimed.

`python3 tools/retain_f5_evidence.py --verify` requires all 22 cases above and
the separate [F5.4 cancellation case](CPU_LOCAL.md#f53-and-f54-acceptance-checklists).
It checks manifest status/clean source/profile identities, every listed raw-file
hash and required artifact, then replays the production serial validators and
QMP checks. For terminal exhaustion it replays the two final register observations
around the live status query, including RIP, HLT, exhausted RCX and parent/vector.
Ten retention regressions cover missing/truncated files, wrong status/profile,
forged serial/QMP proofs even with updated hashes, failed-copy cleanup, size
exhaustion, symlinks/path traversal and preservation after source-output removal.
Four cancellation harness tests cover fixture boundaries and malformed proofs.

For F5.2 the rerun retains 384 masked callback samples with maximum **1,608,000
TSC cycles**, three subsequent PIT ticks, nested IF preservation and exact
reclamation. The invalid-frame fixture retains six returning Rust IRQ samples,
maximum **140,000 cycles**, two process faults with exact reclamation and zero
IRQ UART attempts. These are observations within the existing incomplete
measurement boundary. The unchecked F5.2 criteria above remain engineering work:
complete raw CLI/entry/IRET spans, masked syscall/retirement work, mixed
storage/network/process/device schedules and measured/enforced duration budgets.
No external dependency blocks that work.

Targeted logs and the full-suite result are indexed in
[`F5_CLOSE_OUT_EVIDENCE.json`](F5_CLOSE_OUT_EVIDENCE.json). The first specialized
sequence was stopped by the clean-source prerequisite while the inherited
storage test-wiring fix was being committed; its log is retained as an
interrupted attempt. The remaining cases were rerun from clean `da5a818` with
unchanged deadlines and validators. No passing proof is inferred from that stop.

The complete `cargo xtask test` passed on clean `7c79c11` in 1,212 seconds:
556 kernel library tests, 93 xtask tests, validation/network/SDK/memory checks,
all 52 CPU protection probes, normal/release/recovery boots, session recovery,
scripting, pipelines, power and the final console workflow. The
[raw full-suite log](evidence/f5/full-suite.log), [exit/commit record](evidence/f5/full-suite.json)
and [original manifest contents](evidence/f5/full-suite-manifests.json) are tracked.
The latter includes earlier failed attempts, not 119 passing campaigns.

Two earlier full runs on the same commit remain failed evidence: the network
phase first missed HTTP and follow-on markers within 120 seconds despite guest
terminal readiness; the next run could not bind host TCP port 18080
(`Address already in use`, OS error 48). The index retains both logs and network
manifests, plus the first serial transcript. No cause is asserted for the first
timeout. The third run passed without source, deadline, port or validator changes;
no other process was stopped. The final follow-up commit adds only evidence and
this result note. Regenerable worktree `target/` and `build/` output is removed
after retention; the 23 specialized F5 proofs remain independently replayable.

## October 21 sampled callback budgets

F5.2 remains **Partial**. `InterruptLocal` now owns separate validation
`LatencyBudget` records for masked and returning IRQ callback samples. They retain
saturating sample/exceedance counts and maxima. One admitted CPU serializes
observe/reset/configuration/snapshots with IF clear; these atomics do not supply
a multi-producer counter or coherent concurrent snapshot. Reset clears observations
but preserves the configured limit. Zero defaults to observation only. Release
images contain neither record. Exceeded limits are recorded before a deliberate
`LATENCY_BUDGET_REJECTED kind=masked|irq policy=halt`; the failed path never
restores IF or resumes the workload.

The positive fixture enforces **64,000,000** masked and **8,000,000** IRQ TSC-cycle
regression caps. These conservative caps were chosen above 32 times the tracked
October 20 observations of 1,608,000 and 140,000 cycles, rounded upward. They
are test-campaign caps, not an inferred worst case. The same 128 allocation/free
and nested input/clock iterations produced **384** masked samples with maximum
**38,411,000** cycles and **48** returning IRQ samples with maximum **1,887,000**.
All three mandatory post-workload PIT ticks arrived; both caller IF states,
nesting and exact frame baseline were preserved. Host scheduling/TCG affects
these numbers. The fixture has no NIC/data disk and no physical-time conversion.

| F5.2 subcriterion | Retained local evidence / state |
| --- | --- |
| Sampled observation and enforced caps | [Positive callback campaign](evidence/f5/budget/normal/manifest.json), actual maxima/sample counts in its raw serial log |
| Exceeded masked cap fails the real instrument | [One-cycle masked cap](evidence/f5/budget/exceeded-masked/manifest.json), exact deliberate halt with no workload success |
| Exceeded IRQ cap fails the real instrument | [One-cycle IRQ cap](evidence/f5/budget/exceeded-irq/manifest.json), exact deliberate halt after real PIT entry |
| Boundary, repeated failure, exhaustion and cleanup | Three `latency_budget` host tests in [retained host output](evidence/f5/close-out-host.log) cover equality, repeated refusal, saturating counters, reset/reuse and independent records |
| Raw CLI, teardown, assembly entry/xstate/IRET tails | **Open:** current timestamp placement does not include these complete spans; Rust syscall dispatch now has the separate October 27 samples below |
| Combined storage/network/process/device latency | **Open:** device/context functional schedules are retained in the [F5.4 map](CPU_LOCAL.md#f53-and-f54-acceptance-checklists), but no combined complete-span latency campaign/budget exists |

Reproduce with `python3 tools/test_irq_budget.py --case normal`,
`--case exceeded-masked` and `--case exceeded-irq` from clean committed source.
Four budget harness tests reject forged/missing/duplicate/reordered results,
excessive maxima, absent samples, foreign refusals and unexpected exception output.
No existing workload deadline or test budget was increased. Full-span measurement,
work deferral where necessary, and mixed-workload enforced limits remain local
engineering work; there is no external dependency justifying `Blocked:`.

## October 27 masked syscall dispatch

F5.2 remains **Partial**. A separate validation/performance-only
`InterruptLocal::syscall_work` record samples `genos_syscall_rust` from immediately
before current-process scope admission through dispatch and scope retirement.
The IF-clear/non-IRQ checks refuse an invalid sampling context. Default limit zero
observes only; configured over-cap dispatch records the failed sample, then emits
`LATENCY_BUDGET_REJECTED kind=syscall policy=halt` before assembly can resume the
process. Normal release images contain no syscall budget record or timestamps.
This does not add syscall preemption or defer existing masked work.

The real Ring 3 heap-coordinator workload runs two processes, one per caller IF
state. Ten dispatches exercise allocation admission exhaustion, malformed unmap
denial, successful unmap and exit. Eight deferred heap operations execute with
the correct coordinator IF state. Each process reclaims ten frames and the exact
initial allocated-frame baseline returns. Reset clears samples/max/exceedances
while preserving the configured limit. The shared `LatencyBudget` host tests
cover equal-limit acceptance, repeated refusal, counter exhaustion, reset/reuse
and independent records.

| Campaign | Retained local result |
| --- | --- |
| [Observation](evidence/f5/syscall-budget/observe/manifest.json) | 10 samples; worst observed 1,476,000 TSC cycles; limit zero |
| [Enforced cap](evidence/f5/syscall-budget/normal/manifest.json) | 10 samples; worst observed 1,447,000 cycles; 64,000,000-cycle regression cap; zero exceedances; exact cleanup/reset |
| [Actual exceeded cap](evidence/f5/syscall-budget/exceeded/manifest.json) | One-cycle limit rejects the first real Ring 3 dispatch; no successful workload, exit or reclamation proof follows; live QMP confirms the VM has not reset |

The cap is over 43 times the retained observation maximum, a conservative
regression threshold for this declared fixture, not an inferred worst case.
Host scheduling and TCG affect these cycle values; no physical-time conversion
or pending-edge latency is claimed. The five parser/fixture tests reject wrong
sample counts/caps, missing/reset/cleanup records, malformed process roots,
foreign faults, duplicates, reordering and post-rejection lifecycle progress.
`cargo xtask test` now runs the normal and exceeded campaigns and parser checks.
Reproduce from clean committed source with `python3 tools/test_syscall_budget.py
--case observe|normal|exceeded`; retain/replay with
`python3 tools/retain_f5_evidence.py --verify`.

Remaining F5.2 work: complete raw CLI/entry/xstate/IRET/trampoline spans, complete
masked teardown/retirement, any required work deferral/incremental retirement,
and a combined storage/network/process/device campaign with measured and enforced
full-span budgets and worst observed delivery latency. Syscall samples exclude
assembly entry/return, recorder tail, deferred coordinator work and process
teardown. These are local engineering gaps; no Linux/KVM, hardware, reviewer or
multi-day dependency is needed to implement the remaining reference-VM slice.

The complete locked `cargo xtask test` passed on clean `b1e7ffa`, including the
live dynamic-device, normal syscall-cap and exceeded-cap gates. The
[retained result](evidence/f5/october-27-full/result.json) identifies source and
checksums; its compressed raw-evidence archive includes full-suite serial/QMP,
fixtures and manifests with an internal SHA-256 index. All 48 protection cases
passed across four CPU profiles. Validation/normal kernel and xtask strict Clippy
also passed. F5.2's complete-span and mixed-workload gaps remain unchanged.

## Measured BSP transition brackets (guest run pending)

Only `performance-metrics` exposes the read-only `/SPAN.STATUS` snapshot.
From the first STI, an outer CLI takes a pre-CLI timestamp. For hardware
gates, process-local faults and syscalls the earlier timestamp is the previous
pre-STI or pre-IRET sample. A completed interval is recorded only at the
next enabled-origin entry, after its CLI or gate. This includes assembly,
XSTATE, the actual return and recorder tails. Nested CLI preserves the outer
owner. Nonlocal returns stay open through the trampoline, root restoration
and unpublication until the coordinator restores IF. The IRET row overlaps
the origin rows and includes initial dispatch. No assembly frame changes.

For each row, `inner` is the maximum from inside the mask to the exit hook,
and `upper` is the maximum enclosing interval, both in raw TSC units. The
maxima can come from different events. The upper value can include enabled
execution on either side, even a user timeslice or an intervening IRQ.
It bounds the complete observed spans conservatively. It cannot identify
exact IF-off time or pending-edge latency. Initial boot masking, terminal
paths and the ongoing snapshot interval are excluded. Missing transitions
or regressing timestamps fail the measured image. The normal image omits
the meter. Revert the measured hooks and snapshot together to roll back.

`SPAN_DROP` counts completed masks containing user address-space destruction,
including early refusals. Its inner maximum covers the longest individual
validation/revocation/table walk/scrub/release attempt. Its upper maximum
includes the entire containing interval even when the caller already had IF
clear. Multiple attempts under one mask count once. Separate masks such as
the preceding kernel-root switch remain in the origin totals. This does
not measure wall time from exit to reap.

## Compatibility network exchanges (guest run pending)

The UDP/TCP exchange traps capture scalar arguments and the return frame.
After trampoline retirement, kernel-root activation, process unpublication
and caller IF restoration, the owning coordinator resolves the input and
output mappings and runs the existing bounded transport. It revalidates
copy-out and resumes the same process with the result. No yield, new queue,
other process selection or asynchronous ABI is introduced. A masked caller
stays masked. The measured console requires enabled IF for these exchanges.
A synchronous call still occupies the coordinator until completion or poll
exhaustion. Revert the capture and completion together for rollback.

If PIT delivery occurs while a synchronous exchange has suspended an
armed slice, completion publishes one preemption with the saved syscall
result. This preserves the pending PIC request that the masked path could
deliver on IRET. Multiple deliveries coalesce. An unarmed slice or a call
with no PIT delivery resumes directly. The normal counter copy and error
path are shared. Synthetic ticks do not trigger preemption.
