# October 19 bounded return and terminal qualification

**Implemented, local evidence:** clean source
`a6eefa46869d30ca068b6ed0777d7222b54c9686`, single BSP,
`genos-q35-tcg-v4`, QEMU 11.1.2 TCG, Rust 1.97.0,
firmware SHA-256
`33090cc07675baa5190d9f1e84bf5176b33bcbfa9bacac522961150cdb6dbb2a`.
The harness reports an exact reference-environment match. This extends the
[entry ownership contract](FAULT_CONTAINMENT.md); F1.4 remains partial.

## Implemented slice

Native return admission now checks RIP/RSP below `2^47` independently of mapping
bounds. Current loader bounds already imply this limit; this is defense against
malformed internal bounds, not a newly demonstrated application exploit.
Exact CS/SS, mapping ownership and flag checks remain unchanged.

Six added immutable-source VM fixtures pass:

| Case | Required observation |
| --- | --- |
| `initial-ss`, `syscall-ss`, `irq-ss` | SS corrupted to `0x3b` after validation; real kernel #GP, error `0x38`, at the exact IRET instruction, followed by fatal halt |
| `initial-rip-reject` | Noncanonical internal RIP denied before user admission; software halt with no fabricated CPU exception |
| `user-rsp` | Real user INT captures a noncanonical RSP; software denial terminates only PID 1, followed by existing reclamation and peer-isolation proofs |
| `irq-uart-exhaustion` | Real nested IRQ #PF; terminal UART forced busy after port reads; unchanged 65,536-poll loop exhausts, with two QMP observations of RCX zero, vector/parent 14/32 and HLT at the published CLI/HLT loop |

The exhaustion fixture changes only the terminal UART busy bit and stop-symbol
visibility in assembly. Production entry ownership, polling budget, terminal
halt, dispatch and cleanup stay intact. No frame allocation, new stack, recovery
path or public ABI is introduced. The guest remains running after fatal halt;
serial silence alone is insufficient evidence.

Reserved evidence records now require exact whole lines and case-specific
permission. Appended forged/malformed records, CPU-halt records in software-only
cases, another case's window and returned probes fail validation. Host tests also
reject incorrect, missing or duplicate UART register observations and altered
polling/stop routines. The canonicality regression uses deliberately broad
bounds, testing both canonical boundaries and supervisor/noncanonical addresses.

## Retained runs

`python3 tools/test_fault_containment.py` completed all 26 cases on the source
above: **24 passed; 2 failed**. Artifacts are under
`build/fault-containment-evidence/1792369408903209000/`, with one directory per
case containing source/image/fixture identity, build/serial logs, QMP transcript,
command and manifest. UART observations additionally retain `registers.log`.
Every retained raw-artifact hash was checked against its manifest.

`build/f14-containment-matrix.log` SHA-256:
`cc48ce3858ac4502443700cdefd1c24773dadb129198a2c97f459e3466c7d302`.

`cargo xtask test` passed on the same clean commit, including host tests,
validation/network/storage boots, SDK, memory/protection checks, normal
debug/release boots and recovery. `build/f14-full-test.log` SHA-256:
`24ec132584b06d850bb475faf5d1c20b58ac94a08d5f5ee7ddb57428f319daa4`.
Targeted CPU-context tests (6), exception-filtered tests (8), containment harness
tests (12), UART helper tests (5), formatting, kernel-library strict Clippy and
Markdown links pass.

The expanded Python run initially found a pre-existing test-wiring index missing
the file-tools, jobs, recovery-console and IPv6 network test modules. Its four
entries are restored so discovered test files must match actual compiled test
names; no test is skipped. After that correction, all 189 Python tests pass; the run is retained in
`build/f14-python-final.log`. The lexical unsafe inventory also had inherited
IPv6/shell source-context drift. Its refresh records that context plus the
CPU-context change; the multiset of unsafe construct identities is unchanged.
Neither metadata update constitutes semantic unsafe review.

## Retained failures and remaining scope

The strict `nmi-iret` fixture receives the nested #GP at failed IRET, but the
second accepted QMP NMI never arrives before timeout. `initial-rip` returns
through IRET instead of faulting there, then faults at the noncanonical user
address and fails the unchanged validator. These reproduce documented TCG
limitations, not passing evidence or new recovery contracts. The
[earlier hardware-variant evidence](VERIFICATION.md#october-13-hardware-cpu-exception-and-return-qualification)
passed both strict boundaries at `818a5b1`; it does not qualify this newer source.
This macOS ARM host cannot run the Linux x86_64 KVM variant.

Current-source hardware-variant requalification remains open. Arbitrary repeated emergency events, physical corruption,
second machine checks with MCIP active, SMP and physical-machine qualification
remain outside this slice. No kernel/NMI/machine-check recovery is claimed.
Rollback uses the prior matched kernel/userspace bundle and restores the prior
implicit canonicality check and narrower fixture coverage.

## Close-out criteria and evidence map

**Blocked:** the two strict IRET boundaries require Linux x86_64 with usable KVM,
unavailable on this macOS ARM host. Physical qualification needs an exposed
x86_64 test machine. Recovery is not advertised: first kernel NMI/#MC and nested
faults halt. No passing software refusal substitutes for an actual CPU fault.

The complete immutable `05f253458de039491773b970ad07561868a58aa4` matrix has **38 passes and two strict
TCG failures**. The [tracked index](evidence/f23-f14/index.json) maps all forty
cases to raw serial/QMP/register observations, commands, build logs, fixtures,
source/image identities and hashes under `containment/<case>/`.

| Criterion | Retained cases | Status |
| --- | --- | --- |
| First NMI/#MC and nested IRQ NMI/#MC/#MC-handler #GP halt | `nmi-idle`, `mce-idle`, `irq-nmi`, `irq-mce`, `mce-gp` | Implemented, local evidence |
| Same-IST #PF, IRQ #PF, syscall #GP and real #DF use assembly containment | `exception-pf`, `irq-pf`, `syscall-gp`, `double-fault` | Implemented, local evidence |
| Successful IRET permits later NMI; recursive CPU-local borrowing halts | `nmi-reentry`, `syscall-borrow` | Implemented, local evidence |
| Malformed native state is denied; captured-user denial reclaims only its process | Four `initial-*-reject`/`initial-flags` cases, `user-nt`, `user-rsp` | Implemented, local evidence |
| Actual initial/syscall/IRQ CS/SS return faults halt at IRET | Six `*-cs`/`*-ss` cases | Implemented, local evidence |
| Bounded UART exhaustion halts at unchanged poll limit | `irq-uart-exhaustion`, both QMP register observations | Implemented, local evidence |
| Every published IST claim/release state and both active-flag edges contain NMI | Twelve `ist-claim/release-0..5` plus two `*-unowned` cases | Implemented, local evidence |
| Exact current-source full local gate | Clean `ffbcb4f4663a97fc19f81573493ef872614d7917` reaches all 188 mapping passes, memory, boot, recovery and scripting; later validation pipeline times out, and unchanged separate retry passes | Blocked: uninterrupted full-gate pass under observed host timing |
| Noncanonical RIP faults at IRET; failed IRET unblocks a second NMI | `initial-rip`, `nmi-iret` retain TCG failures; current-source KVM preflights also retained | Blocked: Linux x86_64 KVM backend unavailable |
| Physical-machine qualification | No physical machine exposed | Blocked: physical x86_64 dependency unavailable |

All fourteen new transition cases pass. Fixtures insert only an exported CLI/HLT
barrier into an immutable assembly copy. Counts 0..5 cover every ordered IST
publication state while active; QMP must observe exact HLT/RIP/loop count before
injecting a real NMI. All fourteen frames must name the exact IRQ barrier and interrupted IRQ RSP.
The twelve active-state terminal records additionally prove frame placement on
the original NMI or terminal stack selected by the actual published slot. Nested
entries halt before Rust. The claim-unowned barrier pauses only IRQ vector 32 before active
publication; the release-unowned barrier pauses after active-clear. They require
first-level kernel NMI fatal frames. No Rust/serial callback or synthetic interrupt
is inserted into these transitions. These are state-boundary tests, not every
instruction interruption or physical corruption scenario.

The strict `initial-rip` fixture reaches noncanonical user RIP and faults later,
instead of at IRET. `nmi-iret` reaches nested #GP/halt but its second accepted NMI
never enters before timeout. The unchanged validators reject both. Current-source
KVM preflight records both missing-backend failures; older `818a5b1` hardware
passes do not qualify this source. A QMP NMI-request storm would primarily test
NMI blocking/coalescing after terminal halt, not arbitrarily many delivered
entries, so it is not claimed as storm qualification. Physical corruption,
MCIP-active second #MC, unbounded storms, SMP and emergency recovery remain
unsupported. ADR-0014 remains Proposed; these tests do not establish review or
remote integration.

The production kernel, bootloader, ABI and userspace are unchanged from the task
baseline. The F1.4 harness is unchanged between its matrix and the full-gate
commits; the source identities remain distinct in the index. The final full command
on `ffbcb4f4663a97fc19f81573493ef872614d7917` fails at a later unchanged pipeline deadline after all mapping and
memory cases pass; its separate pipeline retry passes both modes. Neither that
retry nor the earlier successful phases is relabeled as a passing full command. Additional
host coverage is 307 Python tests, including fourteen containment-harness tests;
the full kernel host suite includes the six CPU-context and six page-table tests.
All raw artifact/fixture hashes were checked before retention. Build cleanup
cannot erase this evidence. Containment campaign log SHA-256:
`d4bc98b25171564a77c34b9bea203e6e685a69ec766048f92ef72438d9d26eec`.

## Direct IRQ return checks (guest runs pending)

The ordinary IRQ and normalized PIC return paths pass the five saved IRET
words to the return check before restoring user state and releasing entry
ownership. Kernel returns require CS 8 and low identity-map RIP and RSP.
User returns require native CS and the current process, published root and
hardware CR3 to agree. A malformed owned user return defers fault accounting
and cleanup to the coordinator. Unknown privilege or root authority halts.
Process-local exception dispatch also requires exact user CS and root identity.

The containment harness adds three cases. A high-bit CS is rejected before
initial dispatch. A null CS substituted after admission must fault at the
initial IRET with #GP(0). A user loop with a zero stack pointer must be
terminated on IRQ capture with peer completion and reclamation. These
fixtures extend the historical matrix. They supply no new KVM, physical
or guest evidence until run.
