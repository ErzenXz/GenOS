# Exception nesting and return containment

This is the bounded single-BSP contract for roadmap F1.4. First kernel-origin
faults, NMI and machine checks halt. Supported user-origin faults terminate the
current process and reclaim its resources. Nested entries and double faults
halt in assembly. There is no signal, restart, NMI service or machine-check
recovery interface. Exact qualification and retained failures are recorded in
[VERIFICATION.md](VERIFICATION.md).

## Entry and stack ownership

Every IRQ, generic exception and `int 0x80` stub saves all fifteen GPRs and
clears DF/AC before claiming entry ownership. IF is clear. IRQ/syscall frames
retain the twenty-word `UserContext`; exceptions add vector and error words
before the architectural return frame. CPU-supplied error codes are retained;
other vectors receive a synthetic zero. The guard uses Rust-generated offsets.

The first entry publishes its vector and marks the BSP entry active. It then
redirects all five live TSS IST slots to the existing guarded 16 KiB
double-fault stack before saving user CPU state or calling Rust. Original tops
remain in permanent assembly-owned configuration. The first handler therefore
runs on its original IRQ, privilege, NMI, machine-check or debug stack; any
subsequent hardware IST entry uses the reserved terminal stack.

A nested entry observes the active claim and never calls Rust, saves/restores
FP state, allocates, acquires a lock or accesses process/subsystem state. A
first #DF also goes directly to this terminal path. No typed Rust frame or
Rust handler ever lives on the double-fault stack. Reusing its top for later
terminal hardware frames cannot overwrite a live Rust borrow there. Seven
stacks and fourteen [guard pages](KERNEL_STACKS.md) remain reserved.

The short assembly claim/release windows can be interrupted by NMI before
every IST slot has changed. Such an entry still halts before Rust; its frame
can use an original emergency top. The qualified handler windows begin after
the redirect completes. This does not promise that arbitrary CPU failure in
any assembly instruction can produce a complete diagnostic.

Normal direct returns restore user CPU state, restore all original IST tops
and clear the active flag last, then restore GPRs and execute IRETQ. Nonlocal
process exits release the claim before the scheduler trampoline. The Rust
handler's frame borrow has ended before release. A first fault at IRETQ is
therefore a new kernel-origin fatal entry. A fault from IRETQ attempted inside
an active handler is nested and takes the assembly terminal path. Intel defines
IRET as unblocking NMI even when it faults; the dedicated fixture injects a
second NMI after the failed return to test this boundary. See the
[Intel system-programming manual](https://cdrdv2-public.intel.com/825750/326019-sdm-vol-3c.pdf).

## Terminal reporting and machine checks

The terminal path prints vector, parent vector, error, RIP, CS, interrupted
RSP, CR2 for #PF and the saved-frame address, followed by
`EXCEPTION_TERMINAL_HALT`. UART polling is bounded to 65,536 attempts per byte;
an unavailable transmitter halts immediately after that bound. Linked fixed
strings, sixteen-digit hexadecimal output and at most three call levels bound
the work. A CLI/HLT loop cannot resume the interrupted handler. Diagnostics may
be partial if serial hardware or the terminal stack fails.

Boot enables and reads back CR4.MCE only when CPUID reports both MCE and MCA,
emitting `CPU_MACHINE_CHECK_READY available=1 policy=halt`. Otherwise it leaves
MCE disabled and reports `available=0 policy=unsupported`. The reference proof
requires the former. The kernel does not inspect/clear banks or acknowledge
MCIP for recovery. An injected first #MC is fatal; a synchronous fault inside
that handler is nested. Physical corruption, CPU shutdown conditions, a second
machine check with MCIP active, arbitrary event storms and SMP are outside this
contract.

## Native user return state

Before publishing a process for a slice, and when accepting a syscall/timer
frame, the kernel requires exact native CS/SS, low canonical RIP/RSP for the
four-level profile (independently of mapping bounds), an executable RIP, an RSP inside
the owned user stack, and the admitted RFLAGS mask `0x00250fd7`. Bit 1 and IF
must be set. IOPL, NT, VM, VIF/VIP and reserved bits are rejected. Arithmetic
flags, TF, DF, RF, AC and ID remain admitted; this is not exhaustive testing of
their interactions. Captured user frames additionally require the process CR3.

An invalid internal context reports `USER_RETURN_REJECTED origin=kernel
policy=halt` before entering Ring 3. Invalid captured user state reports
`USER_RETURN_REJECTED origin=user policy=terminate`, records a process-local
#GP identity and uses the existing termination/reclamation path. These are
software denials, not fabricated CPU exception frames. Hardware fixtures
deliberately corrupt return words after validation to require real #GP at
the actual IRETQ site. Public ABI and frame layouts are unchanged.

## Verification

```sh
cargo test -p kernel --lib exception
python3 -m unittest discover -s tools -p test_fault_containment_harness.py
python3 tools/test_fault_containment.py
```

The October 19 immutable-source qualification covered twenty-six cases: scoped syscall borrow denial, nested IRQ #PF, syscall #GP,
same-IST #PF, IRQ NMI/#MC, #MC-handler #GP, failed NMI IRET plus second NMI;
seven corrupt initial/syscall/IRQ returns (CS, SS and initial RIP); a successful IRET control with NMI re-entry; real #DF; initial flag/RIP/RSP/SS denial; user NT
and noncanonical RSP denial with cleanup; first NMI/#MC; and terminal UART
exhaustion. External events use QEMU's documented
[QMP NMI](https://www.qemu.org/docs/master/interop/qemu-qmp-ref.html#command-inject-nmi)
and [monitor machine-check injection](https://www.qemu.org/docs/master/system/monitor.html).

The guard, classification, return validator and cleanup remain production
code. The fixtures alter only deliberate fault sites, barriers, return words
and the #GP gate used to provoke a real #DF, except for the explicit UART
exhaustion fixture described below. Evidence checks exact fault/parent
identity, stack geometry, active-window ordering, return instruction address,
explicit halt and a still-running guest after containment. Reset, exit, paused
guest, missing/duplicate/forged records or resumed dispatch fail qualification.
The pinned TCG implementation leaves NMI blocked when IRET faults and admits
a noncanonical return RIP before its later fault. Those two strict cases remain
qualification failures. A successful IRET control tests second-NMI entry without
substituting for the failed-IRET requirement. Initial/syscall/IRQ corrupt CS
cases independently test real return faults. The target RSP is validated in
software: loading it during IRET does not itself require a #SS. Earlier probes
that assumed otherwise are retained as fixture failures, rather than emulator
qualification gaps. This follows the IRET operation and exceptions in the
[Intel instruction manual](https://www.intel.com/content/dam/www/public/us/en/documents/manuals/64-ia-32-architectures-software-developer-vol-2a-manual.pdf).
Detailed results and source analysis are in [VERIFICATION.md](VERIFICATION.md).

The strict CI `initial-rip` and `nmi-iret` checks now select the explicit
[KVM CPU qualification variant](REFERENCE_VM.md#hardware-cpu-qualification-variant)
to execute the host CPU's return semantics. Their fault sites and validators
are unchanged; accelerator preflight and QMP readback are additionally required.
The earlier TCG failures remain retained and are not passing reference evidence.
Both strict cases passed on that named variant at `818a5b1`, as recorded in the
[October 13 evidence](VERIFICATION.md#october-13-hardware-cpu-exception-and-return-qualification).

The `irq-uart-exhaustion` fixture raises a real nested #PF in the IRQ handler,
then forces only the terminal UART status bit busy after each real port read.
It retains the assembly's exact 65,536-poll loop and exports its stop address.
No diagnostic byte can be sent. Two QMP register observations separated by a
settling interval must show HLT at that CLI/HLT loop, RCX zero, and the nested
#PF/IRQ vector/parent registers; QEMU must remain running. Serial silence alone
does not pass. The dedicated helper rejects altered loop budgets or stop code,
and host tests reject missing, malformed, duplicate or incorrect observations.
This tests bounded output abandonment, not UART recovery. All six added VM
cases pass on clean `a6eefa4`; the complete TCG matrix retains 24 passes and
the two existing IRET qualification failures. Exact source, artifacts and limits
are recorded in the [October 19 qualification](F14_RETURN_QUALIFICATION.md).

Build logs, fixture diffs, hashes, commands, QMP transcripts and success/failure
manifests remain under `build/fault-containment-evidence`. Configured CI jobs do
not establish remote execution. See [Proposed ADR-0014](adr/0014-terminal-entry-ownership.md).

The close-out harness additionally defines fourteen `ist-claim-N` / `ist-release-N`
fixtures (`N=0..5`), plus `ist-claim-unowned` and `ist-release-unowned` for the pre-publication and post-clear edges. An immutable-source assembly barrier pauses after exactly N
IST writes, before claim return or active-clear. QMP must observe HLT at the
published barrier with the expected loop count before injecting NMI. The serial
record must prove nested vector 2, parent IRQ 32, exact interrupted barrier RIP,
IRQ interrupted RSP and the stack selected by the NMI slot's current value.
These fixture-only barriers leave production claim/release stores, active flag
ordering, dispatch and terminal reporting unchanged. Host tests reject missing,
duplicate, malformed or incorrect register observations, fault addresses and
frame geometry. Runtime qualification status and criterion mapping are tracked
in [F1.4 close-out criteria](F14_RETURN_QUALIFICATION.md#close-out-criteria-and-evidence-map).

The [October 20 close-out record](F14_RETURN_QUALIFICATION.md#close-out-criteria-and-evidence-map)
retains 38 passing cases, including all fourteen IST transition states/edges,
and the two unchanged TCG IRET failures. Raw proofs are tracked under
`docs/evidence/f23-f14/`; source, fixture and artifact identities survive build
cleanup. F1.4 remains Blocked on current-source KVM and physical qualification.
