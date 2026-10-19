# Cooperative job ownership (C3 partial)

`kernel/src/jobs.rs` owns bounded records around the real cooperative
[pipeline executor](PIPELINES.md). It is an executable library component,
not connected to the active Ring 3 shell, serial input, or process manager.
The interactive shell still provides only the commands in [TERMINAL.md](TERMINAL.md).
In particular, `jobs`, `fg`, and `bg` are component operations, not advertised
interactive commands. C3 remains unchecked.

## Ownership and bounds

A `JobTable` owns one to four records, each containing one to four stages and
its pipeline's private stream pool. These are logical stages, not managed
processes; these capacities do not enlarge kernel process/handle budgets.
The table rejects invalid budgets. All calls are serialized by its owner.
Stage `start`, `poll`, and `stop` hooks must be bounded and nonblocking.
The owner must yield between `step` calls and accept control events separately.
An infinite loop inside a hook is outside this cooperative contract.

Each successful launch receives a monotonically increasing session-local
`JobId`. Zero is unused; IDs never wrap or recycle during the table lifetime.
They are internal bookkeeping, not process capabilities or cross-session
authority. Finished jobs retain their records and statuses until explicitly
reaped. A full table rejects admission before starting any stage. ID exhaustion
does likewise. Pipeline construction failures use the existing partial-start
cleanup, leaving no job record or terminal change.

| Operation | Component behavior |
| --- | --- |
| `jobs` | Return a fixed-size snapshot of occupied records, foreground ownership and optional exit status |
| `launch` | Admit all pipeline resources before assigning foreground input; reject an occupied foreground slot |
| `fg` | Give a running job input and restore its saved mode; refuse a different foreground owner |
| `bg` | Return that job's input to the shell, preserving its mode for later `fg`; keep executing it |
| `step` | Poll every live stage once, including background jobs; reset a retired mode changer's mode and return terminal ownership after foreground completion |
| `interrupt` | Stop the entire foreground pipeline with status 130; leave background jobs untouched |
| `kill` | Stop the named whole pipeline with status 137, including a background pipeline |
| `terminate_stage` | Retire one logical stage without another poll; reset its mode if it was the last mode changer |
| `reap` | Return the completed status and free its record; refuse running or unknown jobs |

Background execution means continued cooperative work without interactive
input. There is no suspension, resume signal, POSIX process group, or job-control
signal contract. Normal status remains the last stage's status, without pipefail.
Whole-job interruption/kill overrides that result while preserving already
finished stage statuses. Completed pipeline results are immutable.

`Pipeline::terminate` closes unfinished stages' stream authority and invokes
their stop hooks once, without requiring another poll or cancellation
acknowledgement. This handles a full producer pipe and a consumer that always
returns `Pending`. Reaping, repeated controls and table drop do not stop stages
twice. Drop cancels all unfinished jobs and returns foreground input.

## Terminal backend boundary

The table owns a `Terminal` backend, initially assigned to the shell. The backend
supplies a complete opaque, copyable mode snapshot and infallible, bounded
mode/owner setters, including during drop. There is no production serial backend
yet. Mode snapshots do not claim raw/cooked terminal support in the current ABI.

On foreground acquisition the table saves the exact shell mode. Only the current
foreground logical job may request a mode change on behalf of a live stage.
The last stage to change mode owns that snapshot; a later changer supersedes it.
Invalid, finished and stale stage/job controls fail without a terminal change.
Backgrounding saves the job mode only while its mode changer is live.
Backgrounding, foreground completion, interrupt, kill and drop all revoke job input before restoring the saved shell mode. A background job's exit/kill
cannot disturb a different foreground owner. Completion means the whole pipeline
has finished; an individual stage's exit closes its pipe ends but does not by
itself return input while siblings remain active. If that stage was the last
mode changer, `step` restores the saved shell mode before returning, even if a
sibling remains permanently pending. `terminate_stage` applies the same policy
without another poll, including with a full pipe. The job keeps foreground input
until its remaining stages finish or the owner backgrounds/interrupts it. A
background mode changer's retirement clears its saved mode without touching a
different foreground job; a later `fg` uses the then-current shell baseline.
A job that has never changed mode also uses the current shell baseline on each
foreground acquisition, rather than reviving an old shell setting.

Stage indices and JobIds are private controller bookkeeping, not authenticated
process identities. The trusted owner must resolve a real process incarnation
before calling these operations in a future process-manager adapter.

## Retained local tests and remaining work

`cargo test --offline -p kernel --lib jobs::tests` runs fifteen tests covering:

- A real 32-byte pipeline filled by a producer and a permanently pending
  consumer; interruption stops both without another poll, restores shell input
  and mode, leaves a background job live, and admits a subsequent foreground job.
- Foreground/background transitions, saved job modes, background mode denial,
  exclusive ownership and background kill isolation.
- Normal completion and peer-death status propagation through actual stream
  closure, immutable completed records and repeated reap rejection.
- Record exhaustion with completed jobs retained, reuse without stale-ID access,
  identifier overflow refusal and invalid budget rejection.
- Every partial launch failure, pre-start foreground-busy rejection and exact
  attempted-stage cleanup.
- Exact mode restoration and revoke-before-restore callback order for all four
  raw/echo fixture combinations on completion, backgrounding, kill and drop;
  32 full-pipe drop cycles with exactly-once stage cleanup.
- Normal exit of either mode-changing stage with a permanently pending sibling,
  all four raw/echo baseline combinations, and mode reset before the next call.
- 32 full-pipe stage-death cycles without another poll, invalid/repeated/stale
  stage controls, preserved sibling execution and exact-once cleanup.
- Superseded mode-owner death, background owner exit/death and completion while
  another foreground job keeps its own mode, and changed shell settings between
  foreground sessions.
- Minimum/maximum one/four stage and one/four job capacities, rejected startup
  at capacity, and drop with mixed completed/live records.

`cargo test --offline -p kernel --lib pipeline::tests` additionally retains a
whole-pipeline kill test proving zero live streams, empty handle registries,
preserved finished-stage status and exactly-once stop hooks. The backend fixture
checks controller ownership and mode state; it is not a serial prompt or hardware
terminal. These host tests do not prove that a real prompt returns in QEMU.

## Acceptance checklist and retained evidence

This checklist expands **only** the Stage 7 C3 item beginning “Add
foreground/background ownership”. Each unchecked entry is an application/runtime
criterion, not a missing external qualification. Component evidence is retained
in `kernel/src/jobs_tests.rs` and uses the production controller, pipeline,
stream pool and handle tables; its terminal backend is a host fixture. No current
QEMU fixture dispatches these job operations. The existing normal boot/session
recovery gates are regression coverage, not job-control acceptance evidence.

- [ ] **Foreground ownership.** `fg_bg_restore_exact_modes_and_deny_background_changes`
  proves exclusive logical input ownership, repeated foreground acquisition,
  denial of background mode changes and foreground-busy rejection. Missing:
  bind exact live process incarnations to a job and route real keyboard/serial
  input exclusively to its foreground members, with authenticated mode changes.
- [ ] **Background ownership and continued execution.**
  `ctrl_c_stops_full_pipeline_without_polling_and_preserves_background_job`
  retains a live background job after foreground interruption;
  `background_mode_owner_death_discards_saved_mode_without_touching_foreground`
  executes a background stage's normal exit under `step` while a different job
  owns the foreground, and proves background retirement/completion cannot alter
  that job's mode or input ownership. Missing: active shell `jobs`/`fg`/`bg`
  dispatch and a real scheduler workflow that continues background children
  without input authority.
- [ ] **Whole-pipeline interruption.**
  `ctrl_c_stops_full_pipeline_without_polling_and_preserves_background_job`
  fills the real 32-byte pipe, observes `WouldBlock`, then stops both stages
  without another poll, returns 130, restores the fixture terminal and preserves
  background work. Pipeline test
  `kill_closes_full_pipes_and_preserves_finished_stage_and_job_status`
  additionally checks closed streams and empty registries. Missing: route real
  Ctrl-C independently of a waiting shell, cancel all actual pipeline children
  (including scheduler-blocked waits), authenticate membership and retain a
  subsequent prompt command plus process/frame/handle/stream baselines in QEMU.
- [x] **Bounded retained job records in the controller.**
  `record_exhaustion_reaping_and_stale_ids_do_not_start_or_target_new_jobs`
  checks full admission including finished-but-unreaped records, explicit reap,
  reuse and stale-ID denial. `identifier_exhaustion_never_wraps_or_starts_rejected_work`
  checks nonwrapping IDs. `invalid_job_and_stage_budgets_fail_admission` rejects
  zero/excess capacities; `supported_capacity_boundaries_retire_mixed_finished_and_live_jobs_once`
  exercises both endpoints of the one-to-four job/stage bounds and full rejection
  without start hooks. `failed_launch_rolls_back_every_attempted_stage_and_keeps_terminal`
  checks partial launch rollback and no consumed ID/record. Deployment of these
  records in the active shell/process manager remains part of the open ownership
  criteria; these are not additional process slots or application capabilities.
- [ ] **Restore the terminal after a mode-changing process exits.**
  `every_shell_mode_snapshot_restores_after_revoking_input` covers exact mode
  snapshots and revoke-before-restore for complete jobs, backgrounding, kill and
  drop. `mode_changer_exit_restores_baseline_while_siblings_remain_pending`
  covers either logical stage's normal exit with a permanently pending sibling,
  all four fixture mode combinations and denied post-exit changes.
  `unmodified_job_uses_current_shell_mode_on_each_foreground_acquisition`
  covers a changed shell baseline. Missing: a real mode API/backend and a
  Ring 3 process exit after changing mode, followed by a usable prompt.
- [ ] **Restore the terminal after a mode-changing process dies.**
  `mode_changer_death_with_full_pipe_restores_without_another_poll` retains 32
  logical death/reuse cycles, invalid/duplicate/stale controls, no extra poll,
  immediate baseline reset and exact-once stop. `previous_changer_death_cannot_reset_a_live_changers_mode`
  proves an earlier changer cannot reset its successor's mode. Background
  owner-death tests prove saved mode cannot be revived after retirement.
  `drop_stops_live_jobs_once_and_restores_shell_after_mode_change` covers 32
  whole-table full-pipe cleanup cycles. Missing: route authenticated actual
  process exit/fault/kill through this policy and retain real terminal/prompt
  recovery plus exact resource baselines in QEMU. Calling `terminate_stage`
  with a logical index is not evidence of actual process death.

Status: **Partial, local host evidence**. The remaining dependencies are
implementation work available in this repository. This item does not require
physical hardware, an independent reviewer or a multi-day run; it is not marked
Blocked. The single bounded close-out slice here fixes mode-owner retirement,
but does not close the roadmap item.

## Local execution record

Targeted `cargo test --offline -p kernel --lib jobs::tests` passed all 15 tests.
The ten targeted `pipeline::tests` also passed, as did strict kernel-library/test
Clippy, formatting, Markdown links and kernel dependency checks. The committed
tests above are retained regression inputs; no job workflow evidence is inferred
from unrelated boots.

The complete `cargo xtask test` passed (exit 0) on clean implementation commit
`c801853b57c5c5590ccb21bff118eb3c83f78898`: 634 host Rust tests (24 ABI, 500 kernel,
37 shell and 73 xtask), 16 protection-harness and ten session-recovery-harness
tests, ten validation workflows, SDK and physical-allocation rollback checks,
52 individual CPU protection runs across the four declared feature profiles,
normal debug/release/recovery boots, three session-failure cases and both actual
CPU-fault/replacement-allocation session-recovery fixtures. All 84 manifests
report this same clean commit and a passed result. Normal/validation/session
boots match `genos-q35-tcg-v4`; protection manifests retain their explicit CPU
variants. The reference uses QEMU 11.1.2, TCG, one admitted CPU and 512 MiB RAM,
with Rust 1.97.0; firmware and profile hashes are in the manifests. No existing
test, marker, budget or deadline was removed, skipped or relaxed.

Retained local output is `build/c3-jobs-qualification/full-test.log`, SHA-256
`5c56fd1b1dcd42d353425450559abefd28ad5cc085efd0a238fe7ccb6729337c`.
`build/c3-jobs-qualification/evidence-index.json`, SHA-256
`8180f944b79e0e874c84488c6db6f5edfc792e1aca42a5fe576b0ecc30d1e07c`,
indexes all 84 manifests and 437 retained artifacts, including serial logs,
commands and fixture patches under `build/validation-evidence/`,
`build/exception-evidence/`, `build/normal-evidence/`,
`build/session-failure-evidence/` and `build/session-recovery-evidence/`.
Generated compiler output, SDK workspaces, initrd and images were removed after
verification. The documentation-only evidence follow-up changes no executable
source from the tested commit. No remote run or real job-control workflow is
claimed.

Remaining: C1 native spawn/stream grants and scheduler integration, mapping exact
process incarnations to jobs, authenticating terminal changes, stage-death and
mode-owner cleanup in the process manager, a real terminal backend and mode API,
active shell command/parser integration, Ctrl-C routing even while the shell is
waiting for a job, and retained Ring 3/QEMU prompt-return and resource-reclamation
transcripts for stuck/killed pipeline stages. No public ABI or disk format changes.
Rollback removes this module/export and the pipeline termination/status extensions;
no data migration is needed.
