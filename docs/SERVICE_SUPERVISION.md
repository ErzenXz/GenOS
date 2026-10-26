# Service supervision (C1)

**Implemented, local evidence:** all acceptance rows below have retained local
proof on the fixed kernel service contract and reference VM. No criterion in this
supervision item requires an external dependency. This is not an Integrated or
release-level claim.

The production coordinator in `kernel/src/supervision.rs` now owns the running
`ProcessManager` through its backend in `kernel/src/service_process.rs`.
`RuntimeCoordinator::advance` dispatches ordinary process work and then one
bounded service action. The reference boot recipe table is empty. Trusted kernel
boot policy can install up to three immutable recipes through
`RuntimeCoordinator::configure_services`; validation installs real Ring 3 services
through that same manager/dispatch path. This is a fixed kernel-managed namespace,
without a userspace service-management or name-lookup syscall.
[ADR 0018](adr/0018-bounded-service-supervision.md) records the decision.

## Acceptance checklist

The first six rows enumerate every phrase of the Stage 7 C1 supervision item.
The following rows enumerate its previous partial status's integration obligations.
Checks require the retained local results below; they imply no remote CI,
hardware qualification, stable ABI or general multiuser service policy.

| Criterion | Implementation and regression evidence | Retained run |
| --- | --- | --- |
| [x] Supervised process groups. | `service_process::{ServiceRecipe,Group}` and `Backend::{start,poll,stop}` construct fresh members independently of shell-child ownership. `service_probe::case` executes two-member nonzero-exit, UD2-fault and clean-exit groups, then replaces the shell while a peer retains its exact identity and queue. | G; H |
| [x] Service discovery. | `Supervisor::{discover,resolve}` binds owner/service/instance. `RuntimeCoordinator::connect_service` resolves it before `delegate_service_endpoint` checks the complete live group, exact recipient and primary endpoint publication. `service_probe::case` covers wrong owners/recipients, old snapshots, revoked sends after restart/stop and renewed delegation after shell replacement; the host discovery test also covers record reuse. | G; H |
| [x] Restart budgets. | `restart::Budget` enforces 1–8 retries per rolling window with capped exponential backoff. All eight `restart::tests` cover immutable denials, exact expiry, invalid bounds and arithmetic overflow. The real fixture requires the initial attempt plus exactly two retries, then `State::Exhausted`; zero exit never restarts. | H; G |
| [x] Recovery-console availability. | Slot zero and the active shell's allocated frames/handles remain outside service admission. The real fixture fills all three optional slots while checking console/lifecycle capabilities. `run_service_console_probe` requires shell prompt/output during a runtime crash storm and another successful command after exhaustion. The memory image additionally completes a command while physical allocation is denied and the peer remains live. The existing full gate's session fixtures test replacement OOM and usable allocator-free recovery inspection/export. | G; N; R |
| [x] A failed service preserves unrelated authority. | Exact `ProcessKey` cleanup withdraws discovery, revokes sends, cancels requests and reclaims frames. The real fixture retains the peer's endpoint generation, message sender/value and shell authority across each failure. A secondary member's real pending file read cannot complete after cleanup/slot reuse. | G; H |
| [x] A restart storm preserves unrelated authority. | Each runtime iteration performs at most one service start/poll plus bounded cleanup. Peer/message/capability checks span every retry and exhaustion. Runtime console commands and surviving discovery exercise actual dispatch; host `crash_storm_preserves_other_group_bytes_and_console_authority` also retains exact stream bytes. | G; H |
| [x] Real construction and independent ownership. | Members have `parent_key=None`, fresh process incarnations, non-recycled service task IDs and no console/lifecycle grants. Real shell replacement leaves the peer intact. Partial construction is owned before allocation and never discoverable. | G; H |
| [x] Capability-delegating endpoint discovery. | A typed send handle is delegated; receive authority stays with the service. Each member receives its precreated receive handle in RSI. Revocation precedes PID reuse. Real tests reject wrong/stale recipients and old handles. Legacy ambient PID connection remains a separate existing interface, described below. | G; H |
| [x] Runtime/scheduler and exact pending-work cleanup. | The coordinator owns the supervisor; ordinary dispatch uses the existing fair `CpuScheduler`. Deferred VFS/lifecycle/socket completions still validate exact request identity. Group stop uses existing terminal cleanup, endpoint withdrawal, resource revocation and frame reclamation. The real fixture checks late completion rejection and zero frame/active-process delta. | G; H |
| [x] Physical console admission and exhaustion. | Starts search only slots 1–3 and cannot reclaim the active shell's frames or handle table. Each service retains its 64-frame owner quota. `service_probe::run_rollback` injects all 20 physical allocation cutoffs of a two-member minimal ELF group, checks unpublished failure and exact frame/process/registry recovery, then succeeds and cleans up. The guarantee is preserving the live shell and allocator-free fallback, without guaranteeing new-shell construction under arbitrary global OOM. | G; R |
| [x] Malformed admission, clean stop and bounded identifiers. | Real fixtures deny invalid names/images/member counts, duplicate recipes and capacity overflow before effects, and exercise clean exit/explicit stop. Seven host `supervision::tests` also cover every partial stream-pair construction, stop during backoff, running removal, owner cleanup, Drop, reversed clocks and ID/generation exhaustion. | G; H |

## Ownership and discovery

One serialized supervisor reserves logical admission for at most three service
records and three members in total, including while stopped or backing off. This
does not reserve empty optional process slots against shell jobs: resource
conflicts fail construction while preserving those existing owners. Names contain
1–24 lowercase ASCII letters, digits or hyphens; duplicates are denied within an owner.
IDs and instance generations never wrap or recycle within a supervisor lifetime.
Snapshots are local bookkeeping, never standalone authority. Runtime retains its
table across shell replacement.

The real backend accepts only `SERVICE_OWNER`, a kernel-only boot namespace.
Only trusted kernel callers configure recipes, register groups or delegate to an
authenticated recipient. Configuration validates names, duplicate/member limits
and every ELF plan before mutation. Reconfiguration requires no supervisor
records, backend groups or optional processes. Recipes bind immutable
kernel-lifetime images, entry tokens and member counts. Members have no parent,
console or lifecycle authority. They now select the default-deny EndpointService
profile before publication: only lifecycle/metadata and typed endpoint
send/receive/close calls are permitted. The initial receive endpoint is the fixed
recipe grant; additional sends require trusted explicit delegation.
Filesystem (including compatibility reads), ambient output, heap growth, streams,
network, executable/spawn and endpoint creation/discovery calls are denied.
The fixed image/stack and existing process/handle/queue bounds remain in force. Before dispatch the kernel creates each receive
endpoint and passes its handle in RSI. This fixed entry contract adds no syscall
or general native startup ABI.

Discovery publishes only fully constructed groups. Before delegation the snapshot
must resolve again; the adapter checks every member and recipient incarnation and
the primary endpoint's live publication. It grants only send authority. Terminal
cleanup revokes existing sends before slot/PID reuse. The existing PID-based
`connect_endpoint` syscall can target only Developer-profile processes, so guessing
a service PID does not bypass explicit delegation. Developer-to-developer
connections remain ambient and SEC1's broader authority-policy gate stays open.

## Lifecycle and console bounds

A first member exit/fault ends the whole group. Zero exit stops; nonzero exit or
construction failure requests replacement. Construction records its instance
before the first allocation. Partial starts remain unpublished and are reclaimed
before another attempt. The single BSP coordinator serializes construction and
dispatch; no incomplete group executes concurrently with publication.

Stop invalidates pending requests, revokes handles/streams, terminates live
members, reclaims address spaces and discards exact slots. Terminal reclamation
is idempotent. Late external completions fail existing identity checks. Explicit
stop cancels retries; remove, owner cleanup and Drop use the same cleanup.
Before irreversible serial recovery, runtime stops optional groups and refreshes
task rows. Recovery uses the already mapped kernel stack and bounded parser
buffers, requiring no process slot, heap allocation or service endpoint.

The active shell owns its physical frames/slot/handles before service admission;
services use only the other three process slots. Fixed owner quotas and existing
handle/request/stream/socket limits still apply. No allocator bank guarantees
shell reconstruction under global OOM. Existing finite shell replacement is
attempted; failure or budget exhaustion enters the documented
[recovery console](SERIAL_RECOVERY.md). Availability is scoped to the reference VM
and functioning serial device, without a failed-UART hardware claim.

Each step scans at most three records and performs one backend start or poll plus
bounded cleanup. Input and ordinary scheduling run between steps. Runtime uses
hardware monotonic ticks even when boot probes supply synthetic scheduler ticks.
Callbacks neither sleep nor retry within a step.

## Restart policy

Initial starts are free. Every replacement, including a construction failure,
reserves one of 1–8 attempts in a rolling window; success never refunds it. The
first retry is immediately eligible. Each reservation delays the next retry by
the initial backoff, doubling to the cap. Attempts expire at exactly their window
age. A wholly expired window resets the next interval without cancelling an
outstanding delay. `State::Exhausted` is observable and later steps can resume
when the window allows. Trusted remove/re-register creates a fresh budget.

Zero window/backoff, invalid attempt counts and initial delay above the cap are
denied before effects. Reversed time does no backend work. Deadline overflow and
ID exhaustion fail closed without revoking unrelated running groups.

## Local evidence and remaining integration

The [clean merged-source full run and criterion audit](VERIFICATION.md#october-19-aoapaq-merged-acceptance-and-roadmap-audit)
on `f89c9bd` now supplies fresh retained evidence for every acceptance row. Its
memory, normal-image and actual shell-OOM recovery artifacts supersede the
unavailable historical artifacts below for current local verification.

- `cargo test --offline -p kernel --lib supervision::tests`: seven lifecycle,
  stream/handle authority, exhaustion and cleanup regressions.
- `cargo test --offline -p kernel --lib restart::tests`: eight policy regressions.
- `cargo test --offline -p xtask evidence_contract::tests`: marker/phase admission,
  including omitted, duplicated, embedded and corrupted service proofs.
- `cargo xtask test-memory`: real Ring 3 manager fixture, all physical construction
  cutoffs and runtime console transcript with allocation denial.
- `cargo xtask test`: complete committed-source gate, normal debug/release fixture
  isolation and existing shell failure/OOM/fallback cases.

Exact aggregate proofs are `USER_SERVICE_GROUPS_READY` and
`USER_SERVICE_CONSOLE_READY`, plus `USER_SERVICE_ROLLBACK_READY` and
`USER_SERVICE_CONSOLE_PRESSURE_READY` in the memory-fault image. The xtask evidence
contract, retained fixture and `normal_boot::FORBIDDEN` reject missing/altered
proofs and validation leakage into normal builds. Validation manifests retain
source/image hashes, full marker fields, serial logs and reference profile.

### Retained run index

Full `cargo xtask test` passed (exit 0) on clean
`a5b5edaa63b0c891bee4937cf34a702657b3c2a2` on October 19, 2026: 645 Rust host
tests (24 ABI, 506 kernel, 40 shell, 75 xtask), the storage/network/SDK/memory
matrix, all 52 exact-address CPU protection probes across four feature profiles,
normal debug/release acceptance, serial recovery, shell fault/missing-disk/flush
cases, both session recovery fixtures and all ten normal/validation scripting
cases. The manifests match `genos-q35-tcg-v4`, Rust 1.97.0 and QEMU 11.1.2.

This is a historical branch result, not a full-suite result for later merges.
The paths and hashes below record that original run; its ignored `build/`
artifacts are not present in this merge worktree and have not been reverified
here. Fresh merged-source checks are separate from this close-out record.

The checklist's run keys identify these artifacts from that complete run:

| Key | Retained artifact |
| --- | --- |
| H | `build/c1-closeout-full-test.log` (includes all named host regression results) |
| G | `build/validation-evidence/1792435345917631000/serial-memory/` (four exact service proofs, serial log and source/image/profile manifest) |
| N | `build/normal-evidence/1792435899355101000/normal-debug/` and `build/normal-evidence/1792435973438909000/release/` (quiet normal images and commands) |
| R | `build/session-recovery-evidence/1792436144667217000/allocation-failure/` (actual replacement OOM and usable recovery inspection/export); the sibling `cpu-fault/` case also passes |

`build/c1-closeout-evidence-index.json` indexes the source/profile manifests and
log hashes, including earlier failed attempts and separate component passes.
Its SHA-256 is
`645236f17c6f9f195dc29906dac5db73d32bf28f96ff4460c0e95d696fff8213`.
Strict Clippy passed for kernel library/tests, normal and memory-validation kernel
binaries and xtask (`build/c1-closeout-clippy.log`). Formatting, Markdown links
and kernel dependency directions passed. The fixtures prove named lookup and
capability delegation in the real kernel registry and Ring 3 service lifecycle;
a userspace named-service RPC is not claimed.

Earlier full attempts found an obsolete source assertion and an incorrectly
ordered new marker; follow-up commits updated those checks to the actual backend
and execution sequence, preserving their negative requirements. Two unchanged
`79692b9` full attempts then expired at the existing 30-second no-HTTP deadline;
that same source passed both network variants separately. One `a5b5eda` normal
debug component attempt expired at its existing 120-second deadline partway
through commands; the unchanged repeat passed debug and release. The final full
run passed every original budget, including no-HTTP readiness at 24.2 seconds.
The original index includes the failed logs/manifests; no timeout, assertion or
existing test was weakened. Historical `0a1436a` logs absent from this worktree
are not used as current acceptance evidence.

### October 19 merge validation

The working-tree merge of `8dca808` and `db7efbd` passed 635 host Rust tests
(13 ABI, 507 kernel, 40 shell, 75 xtask), `cargo xtask test-memory` and
`cargo xtask test-release`. The memory gate covers the service group's 20
physical allocation cutoffs, all ten cutoffs for each stored program and live
console commands during restart exhaustion and allocation denial. Both normal
debug and release transcripts cover installed-program commands and reject
validation-marker leakage. Formatting, Markdown links and kernel dependency
directions also passed.

Fresh local manifests and serial logs are under:

- `build/validation-evidence/1792436875719768000/serial-memory/`
- `build/normal-evidence/1792436926947089000/normal-debug/`
- `build/normal-evidence/1792437005375969000/release/`

These manifests explicitly identify the uncommitted merge working tree; this
is targeted merge validation, not a clean-commit full-suite or remote CI claim.
The session-recovery harness requires committed source and is run after the
merge commit, separately from these pre-commit results.

Outside this item's fixed reference contract remain user management/discovery
syscalls, mutable configuration, dependency ordering, cross-user policy, broader
endpoint attenuation, guaranteed shell reconstruction under global OOM and
physical-machine qualification. No disk format or compatibility version changes.
Rollback removes the backend/configuration and dispatch hook; existing persisted
data and the prior shell/recovery interface remain compatible.

## SEC1 endpoint-only service slice

The new `service_probe::authority_case` runs through the production service
constructor and real Ring 3 syscall entry. It attempts each denied syscall in
0..256 eight times (1,960 denials), including valid ambient WRITE, compatibility
read, PID discovery and UDP socket-open arguments. Most other denied calls use
zero arguments: this proves early profile admission rather than a complete
well-formed syscall-fuzz campaign. The fixture consumes an explicitly granted
receive endpoint, denies forged/wrong-role/stale handles, fills the endpoint queue
to exhaustion, rejects a trusted adapter's deferred compatibility read exactly
once and checks late completion after cleanup. It also denies a developer PID
connection to a service while admitting trusted send delegation and revoking it
on stop. Existing exit/fault/restart, partial construction and console fixtures
remain required. The [retained SEC1 capsule](evidence/sec1-service-authority/README.md)
contains two passing clean-source memory campaigns and the complete full-suite
run on `3fe9d02`; normal/release images reject the new validation marker.

No ABI number or record changes. A matched prior kernel image rolls back the
policy; running processes are not migrated. Future services needing filesystem,
network or streams require deliberate grants/profiles and new tests. No
authenticated service identity, general delegation/egress policy, broader hostile
workload qualification or independent review is established by this slice.
