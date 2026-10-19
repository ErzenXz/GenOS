# ADR 0018: Bounded service-group coordination

Status: Proposed

## Context

C1 needs service failure containment, discovery and restart control while retaining
a useful console. The current shell owns its launched children and cleans them
all up on termination; it is not an independent service manager. Native spawn and
streams also have bounded library components awaiting process-manager integration.

## Decision

Introduce a host-testable serialized coordinator with three service records and
three reserved optional member slots. Scope names to immutable owner incarnations.
Publish only fully started groups, invalidate discovery before cleanup, and use
non-recycled supervisor-local IDs and instance generations. Discovery snapshots
carry no endpoint or lifecycle authority.

Use on-failure whole-group restart, a rolling window of at most eight retry
reservations and capped exponential delay. Count failed replacement construction;
do not refund successful starts. Zero exit and explicit stop suppress retries.
Perform one backend action per rotating step, with bounded cleanup. Keep console
resources outside the optional-service table and require the eventual backend to
reserve them in the actual process/frame/handle allocators.

## Alternatives and consequences

Putting services under shell-child ownership would couple their lifetime to shell
replacement. Unbounded retries could monopolize allocation/dispatch. A simple
fixed-window counter would allow twice the configured restarts at a boundary.
A general dependency graph is deferred; this slice has no ordering dependencies,
cross-owner discovery, endpoint delegation or userspace configuration language.

The backend is trusted and must synchronously revoke/reap entire groups, including
failed partial starts. Host tests exercise the coordinator with actual stream and
handle tables, but do not establish physical resource reservation or shell liveness.
IDs must never be mixed between supervisor objects. Explicit integration and
Ring 3 proofs are required before closing C1.

## Failure, migration and verification

Admission failure leaves backend resources untouched. Failed starts and member
exit withdraw discovery and converge on exact-instance cleanup. Stop, remove,
owner cleanup and Drop cancel retries and reclaim owned groups. Clock reversal,
deadline overflow and ID exhaustion fail closed. Retained tests and exact
remaining integration criteria are documented in
[SERVICE_SUPERVISION.md](../SERVICE_SUPERVISION.md).

This library adds no syscall, boot behavior or persistent format. Rollback removes
the modules and exports; no data or application migration is required.
