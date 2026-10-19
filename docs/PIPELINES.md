# Cooperative pipeline components (C3 partial)

The active Ring 3 shell still dispatches plain commands. Pipeline syntax and
file redirection are not enabled there. C3 remains unchecked. This slice provides
an executable lifecycle component and syntax admission, building on the C1
[stream pool](STREAMS.md); pipeline integration with C1's application interface
remains open.

`kernel/src/pipeline.rs` owns a `StreamPool<3, 32>` and at most four cooperative
stages. It allocates all connecting pipes before starting any stage. Each stage
has a private two-entry handle registry and a logical identity scoped to that
pipeline; these are not process incarnations or granted Ring 3 capabilities.
No handle or wait token escapes. Stage implementations must do bounded,
nonblocking work per poll. One `step` polls each unfinished stage once, including
consumers while producers are blocked. The caller must yield between steps;
`None` means unfinished, not permission to spin in an interrupt handler.

On stage exit, both owned ends close immediately and its external stop hook runs
once. Downstream readers drain before EOF; upstream writers see `BrokenPeer` if
a consumer exits early. All stages must terminate before the job returns its
normal status, which is the last stage's status (no pipefail). A nonzero upstream
status can therefore accompany a zero pipeline status. Setup errors report the
failed stage and its status, stop every attempted start including the failing
one, and drop all pipe authority. Unattempted stages are not stopped. The caller
must acquire external resources in start, not in the unstarted stage value.
Cancellation returns 130, stops every unfinished stage and closes its authority;
canceling an already finished job preserves its result. Drop also closes all
ends and stops attempted stages exactly once. Generic stages can remain pending
forever; this component provides cancellation, not a scheduler liveness promise.
`terminate(status)` extends the same cleanup to whole-job kill (137), without
polling blocked stages again. The [cooperative job controller](JOBS.md) uses it
for bounded foreground/background ownership and terminal-backend restoration;
neither component is connected to the active shell or process manager.

`kernel/src/pipeline_redirect.rs` provides real partial-I/O source/sink state
machines over a `RedirectIo` backend. Input fills a bounded scratch buffer and
retries pipe writes; output drains a pipe and retries backend partial writes.
Output open chooses truncate or append. Backend operations must be bounded and
nonblocking; a backend supplies authority validation, actual file operations and
rollback/close even after failed open. Zero nonempty writes, oversized counts
and I/O errors terminate the adapter; broken pipe returns 141. Other backend
errors are nonzero stage statuses. Pending scratch bytes are cleared on stop.
These adapters are executable components; no VFS/runtime backend is wired yet.

`userspace/shell/src/pipeline.rs` borrows a syntax plan from at most 80 printable
ASCII bytes: one to four command segments, input `<` on the first segment and
output `>` or `>>` on the last. Redirects follow the segment's command. Empty
segments/targets, duplicate redirects, interior redirection, excess stages,
quotes, escapes, control bytes, semicolons and ampersands fail admission.
This parser does not validate command names or paths, or grant filesystem
rights. It is separate from the active plain-command classifier; the documented
syntax is a component contract, not an advertised interactive command feature.

## Retained tests

- `cargo test --offline -p kernel --lib pipeline`: pipeline tests cover sixteen
  1,024-byte three-stage transfers through 32-byte pipes with slow consumers;
  early consumer exit and broken-peer propagation; last-stage status;
  cancellation/kill with a full pipe, drop, every partial start failure and stage
  budget exhaustion; redirected 1,024-byte transfers with three-byte backend
  writes, truncate/append, failed open, read/write errors and invalid counts.
- `cargo test --offline -p genos-shell --lib pipeline`: two tests cover plan
  admission, redirect modes, malformed/unsupported syntax and byte/stage limits.

The tests execute the production stream, executor and redirection state machines.
External redirection tests use an in-memory backend; they establish adapter
behavior, not VFS durability. Host bounded-completion deadlines establish these
fixtures return; they do not establish a real prompt returning in QEMU.

Remaining: shared userspace/runtime placement or native spawn integration,
actual VFS redirect backend and rights/error mapping, C1 syscalls and grants,
process scheduler parking/wake, process death and blocked-wait cancellation,
interactive dispatch, exit-status display, and QEMU transcripts proving transfers,
partial-launch rollback and a subsequent prompt command without deadlock.
There is no public ABI or disk-format change. Reverting these modules and their
library declarations requires no data migration.
