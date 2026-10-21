# ADR-0026: Bounded selectable child admission

- **Status:** Accepted; implemented with local evidence
- **Date:** 2026-10-21
- **Decision owners:** process/console maintainers
- **Related roadmap gate:** C5 workflow and concurrent application workload
- **Supersedes:** None

## Context and decision

The C5 workload needs eight application processes plus its usable shell. Increase
the fixed manager backing to nine slots and each owner's child-record backing to
eight. Increase the unified registry to 32 so concurrent child records do not
consume capacity reserved for the other fixed handle classes. Keep memory,
stream and image ceilings unchanged. This is a qualified workload floor, not
an architectural ceiling or sustained-workload claim.

Add optional ABI 19 call 68, negotiated feature 512. Arguments are the owner's
lifecycle capability, operation (GET=0, SET=1), limit, and three zero reserved
words. GET requires limit zero; SET accepts 0..8. Return the current admitted
limit; malformed/foreign/stale/wrong-type/wrong-rights requests return invalid
argument. Authenticate against the live owner's unified registry before mutation.

`ProcessHandles` stores the limit and enforces it before consuming generations
or publishing child authority. Finished but unreaped records count. Lowering
below occupied records fails atomically; zero can disable admission when empty.
Cleanup clears entries while preserving the same owner's selected limit; owner
replacement starts with the default eight. All launch paths converge on this
handle reservation. The serial shell exposes query/set as `quota [N]`.

## Alternatives and limits

Compile-time ceilings alone cannot select workload admission during a session.
A shell-only counter could be bypassed by other native spawn calls. Fully dynamic
arrays or a general resource-control hierarchy would require separate allocation,
authority, lifetime and exhaustion contracts. This bounded control selects only
child records; other published quotas remain fixed. It neither persists policy
nor delegates authority and cannot evict already admitted work.

## Compatibility, migration and rollback

The syscall is additive and preserves existing numbers/layouts. Older consumers
can use the capacity returned by SystemInfo; matched images negotiate features.
No storage migration is required. Rollback uses the prior matched kernel/runtime/
shell bundle, restoring the smaller backing capacities and removing call/feature
68/512 together. No process state survives reboot. The runtime trap follows the
existing scalar syscall boundary; no new raw user-memory interface is introduced.

## Verification

Host tests exercise zero/max/overflow/shrink/live occupancy, exhaustion, reuse,
registry denial and cleanup. The native manager gate verifies lifecycle authority,
zero denial, full capacity and shrink rejection with exact cleanup. The unpatched
normal release workflow configures quotas through the real syscall, observes eight
live child identities while the shell responds, rejects excess admission, reaps
all children and compares the physical frame baseline. The combined workflow adds
native streams, interruption, session replacement and QMP-proven guest reboot
with exact saved-byte recovery. Current execution evidence belongs in
[CONSOLE_WORKFLOW.md](../CONSOLE_WORKFLOW.md); code alone is not qualification.
