# ADR-0027: Offline TUF verification and a host A/B update store

- **Status:** Proposed; bounded host implementation, SEC4/SEC5 remain Partial
- **Date:** 2026-10-26
- **Decision owners:** GenOS maintainers
- **Related roadmap gate:** Stage 6 SEC4/SEC5

## Context and decision

The guest has no authenticated boot distribution, trusted wall clock or boot
selection record. GFS2 user files are too small for image updates. Establish a
testable host contract before changing the loader or guest storage format.

Use pinned maintained `tough 0.24.0` with AWS-LC for TUF verification and
RustCrypto SHA-256 for local image rechecks. Do not implement crypto primitives.
Start with local offline repositories, a separately pinned provisioned root,
explicit host-operator authority and a private store. Publish a whole trust and
lifecycle state through sync/rename/directory-sync, and separate verified
download, inactive-slot install, pending activation, consumed attempt and exact
health confirmation. Root/role/time advances survive ordinary refresh errors;
the image release/hash floor survives candidate cancellation and failed health.
Publish each sequential dual-threshold root and its clock/key-reset decision
before reading its successor. Suppress further root requests inside the loader.
Reject unusable disposable-cache checkpoints; non-root cache I/O failures preserve
the previous selected checkpoint. Keep disposable verifier caches inside the
already-reserved store scratch namespace; validate the complete bounded inventory
before explicit unlink/rmdir cleanup on reopen. Interrupted cleanup never promotes
scratch metadata into selected trust. Per-role crash-durable progress remains open.

The [complete contract](../TRUSTED_UPDATES.md) specifies ownership, limits,
authority, time, recovery, migration and evidence. It explicitly excludes guest
deployment, automatic network updates, hostile host storage and claims of full
crash-conformant TUF behavior inside an unfinished upstream refresh.

## Alternatives and consequences

The Rust `tuf` beta client is an alternative maintained API; `tough` exposes the
offline loader, verified target stream and trusted root needed for this slice.
Building a custom signature/metadata scheme duplicates TUF policy and is rejected.
Reusing the mutable `/USER` volume would couple boot images and user snapshots
without capacity or boot recovery evidence. Keeping manual unsigned images
provides no runnable trust/lifecycle failure model.

Host dependencies increase xtask compile cost but leave the kernel/loader ABI
and production boot behavior unchanged. Store format 1 has no automatic migration
or reset. Downgrading the tool must reject unknown state; do not discard state
to force compatibility. Reverting this host tool does not roll back guest data.
Operator-authenticated recovery retains the last confirmed image and trust floors.

## Verification and open implementation

Require positive/denial/expiry/rotation/rollback/exhaustion tests using actual
signed fixtures, real-filesystem interruption/publication and cleanup tests,
strict xtask Clippy and the locked full repository regression on committed source.
Retain exact commands and results in the SEC4/SEC5 evidence capsule.

Before guest integration, define a real loader/partition layout, independently
authenticated root provisioning, trusted time, durable non-root role checkpoints,
protected anti-rollback anchors and a guest-authenticated boot-health channel.
Add native boot failure/recovery and physical interruption qualification before
checking the containing roadmap gates.
