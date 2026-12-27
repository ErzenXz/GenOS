# ADR-0025: Process-owned serial console modes

- **Status:** Proposed
- **Date:** 2026-10-20
- **Decision owners:** process/console maintainers
- **Related roadmap gate:** C3 foreground/background ownership (partial)
- **Supersedes:** None

## Context and decision

Native foreground interruption already authenticates the console process, but
only cooperative component tests represented terminal modes. Add negotiated ABI
19 call 67 / feature 256 for GET/SET of ECHO and LITERAL serial input bits. Preserve
existing syscall numbers and layouts. The [contract](../JOBS.md#native-console-modes)
defines byte delivery, echo, latch precedence and failure behavior.

One fixed manager-owned slot records the exact process key, current bits and the
baseline saved on its first SET. Only a live console process with its exact typed
USE capability may access the API. Foreign/stale/wrong-right controls, unknown
bits/operations and reserved arguments do not mutate state. A foreign input
waiter or armed latch prevents SET; foreign input waits and latch acquisition
cannot take an existing mode owner's authority. There is no allocation, queue,
extra process budget or timeout for mode changes.

## Retirement and backend

Normal exit, fault and kill revoke pending input before exact-owner mode release
and resource reclamation. Supervised child cleanup releases the same state.
Unrelated/stale cleanup cannot restore over the live owner's mode. Replacement
starts with default decoded/echoed serial input. The serial backend clears partial
escape/CR state on transitions, masks echo-disabled pending command lines and
avoids cooked prompts during literal waits. Literal local echo prints only
printable ASCII; arbitrary input control bytes cannot inject terminal escapes.

Keeping modes only in a host fixture leaves no executable serial contract.
Implementing POSIX termios/process groups now would require independent signal,
input delegation and scheduler contracts; those remain open C3 work. This slice
permits only the console owner to change serial input interpretation, so ordinary
background children receive no additional authority.

## Compatibility, review and rollback

Applications negotiate the optional feature; older bundles reject the new call.
No storage format changes. Rollback selects the prior matched kernel/runtime
bundle. The runtime adds one scalar trap with kernel capability authentication;
no new pointer dereference or assembly policy is introduced. This does not
establish PS/2 raw mode, terminal emulation, secrecy against intentional app
output or native pipeline job control.

## Verification

Host state/dispatch tests cover all modes, invalid controls, one-slot exhaustion,
stale identities and 1,000 cleanup/reuse cycles. A real manager validation probe
checks authority, waiter/latch contention, input isolation and exact reclamation;
its injected exit/fault states are identified as fixtures. The independent normal
QEMU fixture executes actual serial byte/echo paths, Ring 3 exit/UD2 and production
manager kill followed by replacement prompt, GET/default, nonce and exact frame
baseline. Negative harness regressions reject malformed/unordered/forged/leaking
proof. `cargo xtask test-console-modes` and the complete `cargo xtask test` consume
that evidence. Exact execution records belong in JOBS.md; configuration alone is
not execution, acceptance, remote integration or C3 closure.

## Proposed extension for foreground pipelines

The normal shell needs to let a pipeline receive input without giving a worker
the shell's console capability or allowing it to disarm Ctrl-C. Optional ABI 19
feature 8192 adds DELEGATE (2) to call 67. The armed shell supplies its console
handle and one typed child handle. The manager checks the owner, child
incarnation, parent and pipeline launch origin. Up to three distinct live
members share one input destination and one exclusive mode claim. A terminal
record returns unavailable without enrollment. Invalid and duplicate requests
fail. Enrollment is sequential after launch. An interactive worker must tolerate
initial denial until enrolled. The shell aborts the group on enrollment error.

Members use their own entry token for GET/SET. Membership comes from the
manager's exact process key. A token alone grants nothing. A mode claim
temporarily restricts input to its holder. Retirement drops the claim and
reveals the unchanged shell mode even with live siblings. DISARM revokes the
group and wakes any parked member with unavailable. The shell retains raw
Ctrl-C. Serial bytes without an eligible waiter are discarded while armed.

Old shells keep the previous latch behavior. Roll back the normal shell with
the kernel, since the new shell requires this feature for pipelines. No disk
migration is needed. Host tests exercise bounded membership and cleanup.
The validation pipeline startup probe exercises real manager operations.
It and the normal shell pass in the
[reference guest boots](../VERIFICATION.md#december-27-reference-boots).
