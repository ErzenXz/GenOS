# Service-group coordination (C1 partial)

`kernel/src/supervision.rs` and `kernel/src/restart.rs` implement a bounded
kernel library component. The running `ProcessManager`, runtime, endpoint
registry and application ABI do not call it. This is a locally tested lifecycle
and admission slice; C1's supervision criterion remains unchecked. The existing
[shell replacement and recovery console](SERIAL_RECOVERY.md) are unchanged.
The proposed contract and alternatives are in
[ADR 0018](adr/0018-bounded-service-supervision.md).

## Ownership and discovery

One serialized supervisor owns up to three service records, with at most three
reserved member slots in total. Registration validates the entire policy, exact
owner `ProcessKey` incarnation, name and member ceiling before any backend call.
Names contain 1–24 lowercase ASCII letters, digits or hyphens. Duplicate names
are rejected within an owner; separate owners can use the same name. Stopped,
throttled and waiting records retain their member reservation until removal.
These are logical admission limits, not reservations in the physical allocator
or existing four-slot process manager.

Kernel callers must authenticate the owner before calling management/discovery
methods. An owner key or name is not a capability. The backend receives the
owner, name, fresh instance and member ceiling; it must resolve a trusted launch
recipe without widening that owner's authority. Service IDs and instance
generations never wrap or recycle within one supervisor. They are local to that
supervisor's lifetime: different supervisor objects can issue identical values.
Keep one table alive across owner reuse, and never mix tables' discovery tokens
or backend namespaces.

Only a complete successful group start publishes a discovery instance. A caller
can resolve the snapshot against the exact owner and current running instance.
Every terminal path unpublishes before cleanup. A failed start publishes
nothing; restart and record reuse invalidate the old snapshot. This lookup does
not grant a process handle, endpoint handle or connection. An eventual endpoint
adapter must perform exact process-incarnation and capability-rights admission
again when delegating authority. There is no userspace discovery syscall yet.

## Lifecycle and bounded work

The trusted `Backend` constructs and owns the fresh process group under its exact
instance, including all partial allocations. Success means the complete group
is ready. Polling reports the first member exit/fault; the coordinator withdraws
discovery and calls stop for the entire group before any replacement can start.
Exit status zero stops cleanly without restart. Nonzero requests restart. Failed
construction also calls stop, even before the first resource allocation.

Stop must synchronously cancel pending requests, revoke group authority, kill
and reap members and release all partial resources. The coordinator calls it
once per attempted group, including on explicit stop, record removal, exact
owner cleanup and supervisor Drop. Explicit stop cancels pending retries and is
idempotent. Owner cleanup removes only that exact incarnation's records. The
backend must neither adopt unrelated processes nor grant console/lifecycle
authority. These are adapter obligations; a trait implementation alone cannot
prove kernel resource reclamation.

Each `step` scans at most three records and performs at most one backend start
or poll, plus its associated cleanup. A rotating cursor admits waiting groups
even when another is always runnable. Callbacks must be bounded, nonblocking and
non-reentrant. No loop sleeps or retries within the same step. The future runtime
must service console input and ordinary process scheduling between steps.

## Restart policy

The initial start is not a restart. Before each replacement construction,
including a failed replacement, a reservation consumes one of 1–8 attempts in a
rolling window. The first retry is immediately eligible. Each reservation delays
the next retry by the initial backoff, then twice that interval, capped at the
configured maximum. Successful starts do not refund attempts or reset backoff.
An attempt expires exactly when its age reaches the window. Once all attempts
expire, the next interval returns to the initial delay; outstanding delays still
apply. Window exhaustion is observable as `State::Exhausted`; later steps can
resume when the window and delay permit. Explicit stop prevents that resumption.

Policies reject zero window/backoff, zero or more than eight attempts and an
initial delay above the cap. Time uses caller-supplied monotonic ticks. Reversed
supervisor time performs no backend operation. Budget denials preserve the
entire budget; deadline overflow fails closed, preventing immediate retries at
`u64::MAX`. Identifier exhaustion stops the affected waiting record without
revoking a different running group. Administrative remove/re-register starts a
new budget and therefore requires trusted management authority.

## Local evidence and remaining integration

`cargo test --offline -p kernel --lib supervision::tests` runs seven regressions.
The backend fixture constructs actual `StreamPool` and typed `HandleTable`
resources; it deliberately retains failed partial constructions for coordinator
cleanup. Failure is injected before each of three stream allocations and after
the last allocation. Tests retain another group's exact queued bytes and
discovery token during a storm, verify the two console/lifecycle handles remain
valid, and check zero leaked streams and once-only cleanup on clean exit,
explicit stop (including during backoff), running removal, owner cleanup and
Drop. Other cases cover scoped/duplicate names,
wrong/stale owners, member/table exhaustion, stale discovery after restart and
record reuse, monotonic IDs, reversed time and generation exhaustion.

`cargo test --offline -p kernel --lib restart::tests` runs eight policy
regressions for crash loops, rolling boundaries, capped/exponential delays,
immutable denials, invalid/full policy limits and timestamp/deadline overflow.
These are host proofs of the production library state machines and real stream
metadata cleanup. The fixture does not allocate physical process frames, execute
Ring 3 services or connect a physical console.

The full `cargo xtask test` passed on clean `0a1436a` on October 19, 2026:
449 kernel, 35 shell and 67 xtask host tests, validation storage/network,
SDK/memory, all six CPU protection cases, normal debug/release console acceptance
and serial recovery. Aggregate output is retained at
`build/c1-supervise-initial-test.log`; per-run source/image/serial identities and
the matching `genos-q35-tcg-v4` profile are retained under
`build/validation-evidence/`, `build/exception-evidence/` and
`build/normal-evidence/`. The follow-up backoff-stop/running-remove regression
adds one kernel test. This is local evidence, without a remote CI claim.

Remaining criteria are a process-manager backend that reserves shell resources,
independent group ownership rather than shell-child ownership, exact terminal
and pending-request cleanup, capability-delegating endpoint discovery,
runtime/scheduler integration and real Ring 3/QEMU failed-service/storm/stop
proofs with a continuously usable shell or recovery console. Current fallback
recovery irreversibly freezes runtime dispatch; it does not demonstrate
independent service availability. There is no new boot configuration, syscall,
disk format or ABI. Reverting this component restores the prior library surface
without changing a running session's behavior.
