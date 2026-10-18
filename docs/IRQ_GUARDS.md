# Ordinary IRQ execution scopes and sampled masked work

This is a partial F5.1/F5.2 implementation for the one admitted BSP. It does not
complete the mutable-state audit, qualify all interrupt latency or enable SMP.

## Context and order

`ExecutionState` tracks ordinary coordinator scope ranks and ordinary IRQ ranks
in separate atomic bit sets. Every returning hardware IRQ callback (timer, PS/2,
MSI-X and unexpected PIC) enters `arch::with_irq_context` with IF clear and retires
that context before returning to assembly. A nested callback or IF-set entry
halts with `EXECUTION_CONTEXT_REJECTED policy=halt`. The existing assembly entry
guard still owns actual nested/emergency entry containment; the new record does
not replace it. Syscalls and synchronous exceptions are not ordinary IRQ scopes.
NMI, machine check and terminal assembly must never call these Rust adapters.

Before their existing cell/slot borrows, the five subsystem adapters check:

| Scope rank | Ordinary coordinator | Ordinary IRQ | Required IF |
| --- | --- | --- | --- |
| Network (0) | Allowed | Refused | Preserved |
| Storage (1) | Allowed | Refused | Preserved |
| Memory (2) | Allowed | Refused | Clear |
| Input (3) | Allowed | Allowed | Clear |
| Clock (4) | Allowed | Allowed | Clear |

Nested ranks must strictly increase within the current context. Repeated or
inverse ranks fail before invoking the callback or borrowing subsystem state,
using the existing subsystem `*_ACCESS_REJECTED policy=halt` marker. Context
checks run in normal as well as debug/validation builds. The IRQ rank set does
not inherit an interrupted coordinator's held network/storage ranks. Masking
prevents ordinary IRQ delivery during memory/input/clock coordinator borrows;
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
Invalid-frame termination still emits bounded UART diagnostics in IRQ context;
its worst duration is not qualified here.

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

Seven host policy tests cover all 25 rank pairs, full rank capacity, every scope's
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

Still open: all remaining mutable objects and unsafe assembly, complete lock
order coverage, IRQ budgets including invalid-frame UART handling, raw masked
spans, mixed storage/network/process workloads, adversarial delayed/nested device
completion/cancellation schedules and an evidence-based duration budget. Removing
this change restores the previous comments-only context policy and IRQ copy/trace;
there is no disk or userspace ABI version change or live state migration.
