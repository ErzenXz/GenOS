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
polling blocked stages again. `terminate_stage(index, status)` closes both ends
of one stage and runs its stop hook without another poll. Surviving downstream
stages drain buffered bytes to EOF; upstream stages see `BrokenPeer`. The normal
last-stage status still applies, including when the last stage was terminated.
Out-of-range and already-finished stage notifications fail without changing the
result or invoking stop again. Indices are private logical stage identities;
this is not an authenticated process-death notification interface.
The [cooperative job controller](JOBS.md) uses whole-job termination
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
  single-stage termination with full upstream/downstream pipes, drain before EOF,
  invalid/repeated termination and cancel/drop after partial termination;
  a four-stage transfer and cancellation with all three pipes full; drop, every
  partial start failure at all four positions and stage
  budget exhaustion; redirected 1,024-byte transfers with three-byte backend
  writes, truncate/append, failed open, read/write errors and invalid counts.
- `cargo test --offline -p genos-shell --lib pipeline`: two tests cover plan
  admission, redirect modes, malformed/unsupported syntax and byte/stage limits.

The tests execute the production stream, executor and redirection state machines.
External redirection tests use an in-memory backend; they establish adapter
behavior, not VFS durability. Host bounded-completion deadlines establish these
fixtures return; they do not establish a real prompt returning in QEMU.

## Acceptance checklist and retained evidence

This checklist expands both adjacent C3 roadmap items: implementation of
redirection/multi-stage pipelines with defined status and partial-failure
cleanup, and oversized transfers with slow/early consumers, peer death,
blocked cancellation and prompt return without deadlock. Checked component
contracts below do not check the application workflow they support. The
committed tests are retained regression inputs; the local execution record
below identifies the test output and source commit.

- [ ] **Redirection available to applications.** `pipeline_redirect.rs` implements
  input and truncate/append output adapters. Its tests
  `redirected_transfer_retries_partial_writes_and_truncates_or_appends`,
  `failed_open_closes_both_attempted_resources` and
  `read_write_and_invalid_count_failures_return_and_close` retain positive,
  partial-count, failed-open, I/O-error and invalid-count evidence. The backend
  is in-memory; a real VFS backend, rights/error mapping and active shell
  execution remain missing. Host adapter evidence does not prove file changes
  through the application interface or persistent acknowledgements.
- [ ] **Multi-stage pipelines execute after C1 streams.** `Pipeline::new` uses
  the production C1 pool, with all pipes admitted before any stage starts.
  `four_stage_capacity_transfers_and_cancels_with_every_pipe_full` exercises the
  maximum four stages/three pipes, and
  `stage_budget_rejects_before_start_and_single_stage_has_no_pipe` retains
  zero/excess-stage denial before startup. The separate shell parser tests
  `plans_three_stages_and_redirect_modes_without_copying_arguments` and
  `rejects_malformed_unsupported_and_exhausted_plans` retain syntax and budget
  admission. Active shell dispatch, native startup/stdio grants and process
  scheduler integration remain missing. The [C1 stream interface](STREAMS.md)
  exists; the [complete native spawn adapter](NATIVE_SPAWN.md) remains partial.
- [x] **Pipeline exit status defined.** All stages must finish; normal status is
  the last stage's status, without pipefail. Whole-job cancellation/kill uses
  130/137 and preserves an already finished job's result.
  `three_stage_slow_transfer_exceeds_every_buffer_and_last_status_wins` retains
  upstream 7 with downstream/pipeline 0;
  `terminating_each_stage_returns_and_rejects_invalid_or_repeated_notifications`
  covers last-stage death, preserved results and rejected late notifications.
  Showing that status in the active shell remains part of application dispatch.
- [x] **Partial-failure cleanup defined and implemented in the executor.**
  `every_partial_start_failure_stops_only_attempted_stages` fails each of four
  start positions, stops the failed/earlier attempts once and never stops an
  unattempted stage. `failed_open_closes_both_attempted_resources` covers failed
  redirect setup. Drop closes all pipe authority; cancellation/termination
  tests assert zero live streams, empty stage registries and one stop per stage.
  Actual partial native launch rollback still needs its own QEMU proof.
- [x] **Component transfers exceed every pipe buffer with slow consumers.**
  `three_stage_slow_transfer_exceeds_every_buffer_and_last_status_wins` transfers
  exactly 1,024 bytes through both 32-byte pipes sixteen times; consumers only
  poll I/O every fifth step. The four-stage test also verifies exact output
  through all three pipes. Each completion has a 20,000-step host deadline.
  This is a cooperative-executor result, not a scheduler liveness claim.
- [x] **Early-exiting consumers propagate broken peers.**
  `early_consumer_exit_propagates_broken_peer_and_returns` stops after three
  bytes and verifies both upstream statuses are 141, downstream status is zero
  and every owned resource is retired within the host deadline.
- [ ] **Actual peer process death while neighbors are blocked.** The component
  regression
  `terminated_middle_stage_breaks_full_upstream_and_drains_full_downstream`
  retires a relay with two full pipes and a private pending byte, verifies only
  queued downstream bytes survive, then EOF, upstream 141 and exact cleanup.
  `terminating_single_stage_and_canceling_after_partial_death_stop_once` covers
  single-stage death and cancellation/drop afterwards. Missing: authenticate a
  real process incarnation, route exit/fault/kill to pipeline completion and
  retain a Ring 3 pipeline transcript. Calling a logical-stage API is not proof
  of process death.
- [ ] **Cancellation while scheduler-blocked.** Existing component tests cancel
  with a full pipe, and the four-stage capacity test first verifies all three
  writers return `WouldBlock`, then cancels without another stage poll.
  Runtime streams independently have scheduler wait/cancel evidence in
  [STREAMS.md](STREAMS.md#acceptance-checklist-and-retained-evidence). Missing:
  park actual pipeline children, cancel their waits as one pipeline and prove
  scheduler/process/stream cleanup. The cooperative fixture never parks.
- [ ] **The prompt returns without deadlock for every required scenario.**
  Host completion deadlines prove only component return. Missing: a QEMU
  transcript dispatching the real pipeline, oversized slow/early-consumer,
  peer-death, blocked-cancel and partial-launch-failure cases, followed by an
  independently checked prompt command and resource baselines. Neither the
  current normal-shell transcript nor the stream syscall fixture executes
  these shell workflows.

These remaining dependencies are implementation work available in this
repository; no physical hardware, independent human review or multi-day run is
required by these two items. Their status remains **Partial**, not **Blocked**.

## Local execution record

The close-out component slice adds per-stage termination and four-stage
capacity/full-pipe regressions. Targeted execution passed 14 kernel tests
matching `pipeline` (including one job-controller test) and both shell pipeline
parser tests. Strict kernel-library/test Clippy, formatting, Markdown links and
kernel dependency checks passed. No application workflow or full C3 completion
is inferred from these commands.

The complete `cargo xtask test` passed (exit 0) on clean source
`f75f9feb8dd75369f368e749e75969adc9914ef5`, including all 609 host Rust tests,
16 protection-harness tests, ten validation workflows, 52 individual CPU
protection runs across the declared feature profiles, and normal debug/release
and recovery boots. Each manifest records this same clean commit and a passed
result. Fourteen additional protection-group summary manifests also passed.
Validation/normal boots matched `genos-q35-tcg-v4`; protection manifests retain
their explicit CPU variants. No existing test, marker, budget or deadline was
removed, skipped or relaxed. The later documentation-only commit changes no
executable source from this tested commit.

Retained local command output is
`build/c3-pipeline-qualification/full-test.log`, SHA-256
`97fd1042b2a0e52d7cc94491da84adfd9e1dc1bee0a59347fc53750c1b176070`.
`build/c3-pipeline-qualification/evidence-index.json` records every manifest and
the paths/hashes of retained serial logs, commands and fixture patches under
`build/validation-evidence/`, `build/exception-evidence/` and
`build/normal-evidence/`. Its SHA-256 is
`f5cb8b7b495d96fe7bc361f066a2e368b79746121ac18691efdcd71dc13a5a95`.
These system boots check regressions in the existing runtime; they do not
execute the missing shell-pipeline workflows. Generated target output, exported
SDK workspaces, initrd and VM images were removed after verification; the
regression sources, evidence and fixture patches remain. No remote run is claimed.

Remaining: shared userspace/runtime placement or native spawn integration,
actual VFS redirect backend and rights/error mapping, integration with existing
C1 syscalls and grants,
process scheduler parking/wake, process death and blocked-wait cancellation,
interactive dispatch, exit-status display, and QEMU transcripts proving transfers,
partial-launch rollback and a subsequent prompt command without deadlock.
There is no public ABI or disk-format change. Reverting these modules and their
library declarations requires no data migration.
