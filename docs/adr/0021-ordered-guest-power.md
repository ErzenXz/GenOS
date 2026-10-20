# ADR 0021: Ordered guest power requests

Status: Accepted for the experimental reference VM

## Context

Exit/replacement exists, but a host stop cannot acknowledge service quiescence or
storage draining. The existing graphical power helpers bypass both contracts.
The active native shell needs an authorized path through the real coordinator.

## Decision

Add negotiated ABI 19 call 66 (feature 128) for shutdown/reboot, authorized by the
live boot console's typed supervisor capability and console authority. The local
console is trusted; no multiuser identity or permission policy is introduced.
Park the caller and freeze dispatch before cleanup. Stop service groups, reclaim
all processes and deferred work, cancel/reset networking, seal storage writes and
perform a bounded final flush before the platform request. Preserve permanent DMA
ownership after reset or timeout. Do not replay dirty/quarantined cache during drain.

Support only the reference Q35/ICH9 PM1a S5/reset encoding after explicit chipset
and enabled PMBASE validation. A request returning after its budget is a failure.
Every stop/drain/platform failure enters independent serial inspection without
resuming userspace or admitting force/retry. Absent storage permits a stop with
an explicit unavailable outcome and no storage acknowledgement.

## Alternatives and consequences

Reusing the legacy bare power-port helpers would omit ordering and failures.
A general ACPI interpreter and multiuser power service exceed the current named
profile. A separate new capability would duplicate the trusted boot supervisor
role; this extension instead explicitly widens that role while continuing to
withhold it from children and optional services. Existing applications negotiate
the additive feature before use. Network cancellation does not guarantee delivery
of application bytes; no graceful protocol close or physical power-loss claim is added.

## Migration, rollback and verification

No persistent format, ABI version or application layout changes. Remove the
call/feature/commands and coordinator implementation together to roll back.
Host tests cover shape/authority, exhaustion, cleanup, flush/reset failure and
unsupported platform. Native probes execute real service groups and exact frame
reclamation. The clean-source power gate requires ordered serial evidence and
QMP guest shutdown/reset events; reboot must restore a guest-written nonce.
The [criterion checklist](../GUEST_POWER.md#acceptance-checklist-and-retained-evidence)
owns retained run identities and scope. Host termination is never substituted
for a guest event.
