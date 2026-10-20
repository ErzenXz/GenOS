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

Current-source hardware-variant requalification remains open. Partial IST
claim/release windows, arbitrary repeated emergency events, physical corruption,
second machine checks with MCIP active, SMP and physical-machine qualification
remain outside this slice. No kernel/NMI/machine-check recovery is claimed.
Rollback uses the prior matched kernel/userspace bundle and restores the prior
implicit canonicality check and narrower fixture coverage.

## Close-out criteria and evidence map

The target is the documented single-BSP fatal-containment policy. Recovery is
not an acceptance criterion: kernel-origin NMI/#MC and nested exceptions halt.
Physical corruption, second #MC with MCIP active, SMP and arbitrary event storms
remain outside that policy; they have no retained qualification evidence.

| Criterion | Retained evidence | Status |
| --- | --- | --- |
| First NMI and supported #MC delivery halt; nested IRQ NMI/#MC and #MC-handler #GP halt without Rust re-entry | October 19 `nmi-idle`, `mce-idle`, `irq-nmi`, `irq-mce`, `mce-gp` manifests/serial/QMP in the campaign above | Implemented, local evidence |
| Same-IST #PF and real #DF use assembly terminal containment | October 19 `exception-pf`, `double-fault` manifests and stack geometry | Implemented, local evidence |
| Malformed initial/captured native return state fails admission; process-local denial reclaims resources and preserves peers | October 19 `initial-flags`, `initial-rip-reject`, `initial-rsp-reject`, `initial-ss-reject`, `user-nt`, `user-rsp` | Implemented, local evidence |
| Real initial/syscall/IRQ CS/SS IRET faults halt at the actual return instruction | October 19 six `*-cs`/`*-ss` fixtures | Implemented, local evidence |
| Terminal UART exhaustion halts at the unchanged poll budget | October 19 `irq-uart-exhaustion` plus two register observations | Implemented, local evidence |
| NMI in each partial IST claim/release state terminates before Rust, on the actual currently published stack | New `ist-claim-0` through `ist-claim-5`, `ist-release-0` through `ist-release-5` and two `*-unowned` fixtures; runtime evidence pending | Planned local execution |
| Current source rejects noncanonical RIP at IRET and delivers second NMI after failed IRET | October 19 strict TCG failures; older `818a5b1` KVM passes do not qualify current source | Blocked: Linux x86_64 host with usable KVM CPU qualification backend |

The transition fixtures add only an exported CLI/HLT barrier to one assembly
claim/release loop in an immutable-source copy. Counts 0..5 cover the complete
ordered set of published IST states, including the fully redirected/restored
state before return/active-clear. The host observes HLT, exact next RIP and loop
count before injecting a real NMI. The resulting frame must name that exact
barrier and an IRQ-stack interrupted RSP; NMI must use its original stack while
its TSS slot is original, and the terminal stack while redirected. Missing,
duplicate, forged, wrong-stack or wrong-address records fail. No Rust callback,
serial call or synthetic interrupt is inserted into the transition. These tests
cover slot publication boundaries, not every possible instruction or hardware
corruption within a store.

Two additional unowned barriers cover claim before active publication (only IRQ vector 32 pauses, so first NMI cannot recurse into that barrier) and release after active-clear. These require a first-level kernel NMI fatal record at the exact interrupted IRQ barrier, rather than a nested terminal record.
