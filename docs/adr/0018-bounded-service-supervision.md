# ADR 0018: Bounded service-group coordination

Status: Accepted (fixed kernel-managed reference contract)

## Context

C1 needs service failure containment, discovery and restart control while retaining
a useful console. Shell-owned jobs are cleaned up on shell termination, so service
groups require independent ownership and exact-incarnation cleanup.

## Decision

Introduce a host-testable serialized coordinator with three service records and
three reserved optional member slots. Scope names to immutable owner incarnations.
Publish only fully started groups, invalidate discovery before cleanup, and use
non-recycled supervisor-local IDs and instance generations. Discovery snapshots
carry no endpoint or lifecycle authority.

Use on-failure whole-group restart, a rolling window of at most eight retry
reservations and capped exponential delay. Count failed replacement construction;
do not refund successful starts. Zero exit and explicit stop suppress retries.
Perform one backend action per rotating step, with bounded cleanup. Runtime owns
the real process-manager backend and steps it after ordinary process dispatch,
using hardware monotonic time. Trusted boot recipes bind immutable ELF images;
members have no parent, console or lifecycle authority. Reserve process slot zero
for the already allocated live shell, preserving its private frames and handles.
If shell reconstruction fails, bounded recovery buffers use the existing mapped
kernel stack without a process slot or allocation. A separate allocator reserve
guaranteeing a new shell under global OOM is outside this contract.

## Alternatives and consequences

Putting services under shell-child ownership would couple their lifetime to shell
replacement. Unbounded retries could monopolize allocation/dispatch. A simple
fixed-window counter would allow twice the configured restarts at a boundary.
A general dependency graph is deferred; this slice has no ordering dependencies,
cross-owner discovery or userspace configuration language. Named discovery can
delegate only a typed send capability after exact group/recipient checks. The
existing ambient PID connection syscall remains a separate limitation.

The backend synchronously revokes/reaps whole groups, including failed partial
starts. Runtime retains its supervisor across shell replacement. IDs must never
be mixed between supervisor objects. Host policy tests and real Ring 3 group,
rollback and console-dispatch fixtures cover this reference contract; the
criterion checklist and retained run identities are in the service document.

## Failure, migration and verification

Admission failure leaves backend resources untouched. Failed starts and member
exit withdraw discovery and converge on exact-instance cleanup. Stop, remove,
owner cleanup and Drop cancel retries and reclaim owned groups. Clock reversal,
deadline overflow and ID exhaustion fail closed. Retained tests and exact
remaining integration criteria are documented in
[SERVICE_SUPERVISION.md](../SERVICE_SUPERVISION.md).

No syscall or persistent format changes. The normal boot recipe table is empty;
trusted kernel boot policy can configure services. Rollback removes backend,
configuration and dispatch integration; no data or application migration is
required.
