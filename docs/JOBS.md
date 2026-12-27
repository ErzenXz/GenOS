# Native interruption, console modes and job ownership (C3)

Native foreground pipelines now use an authenticated, process-owned Ctrl-C
latch independently of parked keyboard waits; see [the native slice](#native-foreground-interruption).
The [native console mode API](#native-console-modes) restores serial modes on
console-owner retirement. The [resumable native runner](#resumable-native-pipeline-runner)
now retains execution state between turns. The normal shell uses that runner for two background records.

## Normal shell background pipelines

`bg PIPELINE > FILE` starts up to three native children with a separate output
file. The file must already exist. Use `>>` to append. Redirection opens before
child launch, so a later failure can leave a truncated file or partial output.
The shell keeps each child's typed process handle. Pipeline IDs are monotonic
within the session and separate from process jobs. A completed record still
occupies a slot until collected. A replacement shell starts fresh.

Use `jobs` to find an ID. `fg ID` resumes a paused group and waits with Ctrl-C
armed. `cancel ID` and `stop %ID` cancel the whole pipeline with status 130.
Collection preserves an already finished result. `pause %ID` suspends live
children and freezes pumping. Admitted I/O and timers can still complete.
`resume %ID` restarts dispatch. A partial control failure terminates the
group and retains status 2. `waitfor %ID TICKS` polls immediately, then
sleeps at most 0–1000 times and collects on completion. A timeout retains
the ID. Batch pause, resume and stop cover both tables. Use distinct files.

A pipeline with no input redirect closes its unused feed before allocating
the next pair. Setup then needs three of the shell's four stream ends.
A second such pipeline fits with one retained drain. A pipeline with file
input needs all four ends during setup. Known stream overcommit fails before
truncation. Process quotas and the global eight-pipe budget still apply.
Two retained records do not guarantee capacity for a third foreground launch.

The shell advances runnable pipelines before keyboard waits, between foreground
turns, during bounded process waits and before commands dispatched by a script.
Synchronous commands can delay pumping. Scripts keep their restricted grammar.
Each pipeline has a cumulative 4,096-turn limit.

### Foreground input and mode ownership

The [mode extension](adr/0025-console-mode-ownership.md#proposed-extension-for-foreground-pipelines)
lets the normal shell delegate keyboard waits and serial mode changes to up to
three exact pipeline children. A parked member is announced with
`pipeline key ready` when it first becomes the active reader. Raw Ctrl-C still
goes to the shell. Bytes without a waiting foreground reader are discarded.
Run `pipe | cat` to exercise a diagnostic reader. It requests literal input
without echo and returns the first byte as its exit status. An exclamation
mark deliberately faults this diagnostic stage. The validation shell retains
its earlier foreground wrapper and exercises delegation in the manager probe.

Host tests cover group and record bounds, stale identities, mode restoration,
partial control failure, timeout retention and cleanup. `cargo xtask
test-pipelines` and `python3 tools/test_console_workflow.py` pass in the
[reference guest boots](VERIFICATION.md#december-27-reference-boots). The older evidence below describes the revisions that produced it.

The following sections describe the separate cooperative library in
`kernel/src/jobs.rs`. Its stage and terminal hooks are independent of the
normal shell's native process handles.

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
mode/owner setters, including during drop. This cooperative backend is separate from the native serial backend described
[below](#native-console-modes); it has no process-manager adapter.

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

The guest column of this table closes the checklist. All three boots ran on clean
`58b604d6` in the reference environment and end with no jobs and unchanged frame
counts. Transcripts are in
[the evidence folder](evidence/december-27-reference-boots/README.md).

| Clause | What the guest shows |
| --- | --- |
| Foreground ownership | `fg 1` gives the parked `pipe` reader the keyboard (`pipeline key ready`). Before that, the same job in the background reads nothing while shell commands arrive intact. The manager probe checks exact child membership and revocation. |
| Background execution | Pipelines 1 and 2 stay live across shell commands. A third `bg` is refused. `gen \| slow` starts in the background, survives cancellation of pipeline 4 and finishes `0,0` after `fg 3`. A background `gen` finishes under `waitfor %5` without coming forward. |
| Whole-pipeline interruption | Ctrl-C stops all three stages of `gen \| cat \| hold` with status 130 while a separate background pipeline stays live. |
| Mode restored after exit | In `pipe \| pipe` the first reader exits while its sibling lives. The sibling then takes the released mode, and the prompt echoes afterwards. |
| Mode restored after death | In `pipe \| cat` the reader faults while `cat` is alive. `fg 1` then Ctrl-C kills a reader while pipeline 2 runs. The prompt echoes after both. |

Killing one named member of a foreground group is not a shell operation; death of a
single member is shown by the fault case. The entries below keep their original
component evidence. Their "Missing" notes predate this table.

This checklist expands **only** the Stage 7 C3 item beginning “Add
foreground/background ownership”. Each entry is an application/runtime
criterion, not a missing external qualification. Component evidence is retained
in `kernel/src/jobs_tests.rs` and uses the production controller, pipeline,
stream pool and handle tables; its terminal backend is a host fixture. The native interruption workflow is distinct from these cooperative job operations. The existing normal boot/session
recovery gates are regression coverage, not job-control acceptance evidence.

- [x] **Foreground ownership.** `fg_bg_restore_exact_modes_and_deny_background_changes`
  proves exclusive logical input ownership, repeated foreground acquisition,
  denial of background mode changes and foreground-busy rejection. Missing:
  bind exact live process incarnations to a job and route real keyboard/serial
  input exclusively to its foreground members, with authenticated mode changes.
- [x] **Background ownership and continued execution.**
  `ctrl_c_stops_full_pipeline_without_polling_and_preserves_background_job`
  retains a live background job after foreground interruption;
  `background_mode_owner_death_discards_saved_mode_without_touching_foreground`
  executes a background stage's normal exit under `step` while a different job
  owns the foreground, and proves background retirement/completion cannot alter
  that job's mode or input ownership. Missing: active shell `jobs`/`fg`/`bg`
  dispatch and a real scheduler workflow that continues background children
  without input authority. The [resumable runner](#resumable-native-pipeline-runner)
  completes the bounded execution-pump dependency; its interleaved host fixtures
  do not establish native scheduler membership or input isolation.
- [x] **Whole-pipeline interruption.** The [native execution record](#october-20-native-interruption-execution-record)
  now retains actual foreground pipeline interruption through typed child
  capabilities, scheduler-blocked wait cancellation, subsequent prompt commands,
  repeat admission and exact frame baselines in normal/validation QEMU. The
  manager probe retains authority, exclusive-arm exhaustion, incarnation reuse,
  and exact process/stream/registry cleanup. Existing component full-pipe tests
  remain. Missing for the complete job-control criterion: native foreground/
  background group membership and a scheduler workflow proving interruption
  preserves an independently executing background job. No such ownership or
  background-preservation proof is inferred from the foreground-only workflow.
  [Current-source normal/validation transcripts](#october-20-21-console-mode-execution-record)
  retain the same 122-step foreground pipeline regression on `e29031f`.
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
- [x] **Resumable native execution dependency.** `pipeline_run::Job::start` and
  `step` retain real native handle/I/O state without borrowing a command line;
  the active `run` wrapper drives this same pump. Six permanent regression tests
  cover interleaved independent backend fixtures, single output acknowledgements,
  full-pipe/partial-output interruption and drop, failed admission, malformed
  acknowledgements, cumulative deadline exhaustion and immutable completion.
  This is not a native foreground/background ownership result. See the
  [bounded contract and execution record](#resumable-native-pipeline-runner).
- [x] **Restore the terminal after a mode-changing process exits.**
  `every_shell_mode_snapshot_restores_after_revoking_input` covers exact mode
  snapshots and revoke-before-restore for complete jobs, backgrounding, kill and
  drop. `mode_changer_exit_restores_baseline_while_siblings_remain_pending`
  covers either logical stage's normal exit with a permanently pending sibling,
  all four fixture mode combinations and denied post-exit changes.
  `unmodified_job_uses_current_shell_mode_on_each_foreground_acquisition`
  covers a changed shell baseline. The native serial mode slice below adds a
  real API/backend and a mode-changing Ring 3 console owner's exit followed by
  replacement input, a nonce command and exact frames. Still missing: mode/input
  delegation to foreground pipeline members and restoration while live siblings
  remain; the console-owner proof does not establish this group policy.
- [x] **Restore the terminal after a mode-changing process dies.**
  `mode_changer_death_with_full_pipe_restores_without_another_poll` retains 32
  logical death/reuse cycles, invalid/duplicate/stale controls, no extra poll,
  immediate baseline reset and exact-once stop. `previous_changer_death_cannot_reset_a_live_changers_mode`
  proves an earlier changer cannot reset its successor's mode. Background
  owner-death tests prove saved mode cannot be revived after retirement.
  `drop_stops_live_jobs_once_and_restores_shell_after_mode_change` covers 32
  whole-table full-pipe cleanup cycles. The native serial mode slice below adds
  authenticated mode state and common actual console-owner fault/kill cleanup,
  with real CPU fault, manager kill, replacement input and exact frames. Still
  missing: foreground/background member retirement while another group or
  sibling remains live. Calling `terminate_stage` with a logical index does not
  establish that native group policy.

Status: **Implemented, local reference-VM evidence.** It does not cover physical
hardware, suspend signals, POSIX process groups or more than two background
pipelines.

## Historical component execution record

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

Historical remaining work included native integration and Ctrl-C routing. The
following native slice supersedes only interruption; exact background process-job
membership, terminal mode authority/cleanup, active `jobs`/`fg`/`bg` commands and
their Ring 3 prompt/resource evidence remain open. The older cooperative changes
had no public ABI or disk format changes.
Rollback removes this module/export and the pipeline termination/status extensions;
no data migration is needed.


## Native foreground interruption

Optional ABI 19 feature 64 (`USER_FEATURE_CONSOLE_INTERRUPT`) adds call 65,
`console_interrupt(console, operation)`. ARM (0) exclusively arms a live console
owner's latch; TAKE (1) consumes its coalesced pending bit and returns 0/1;
DISARM (2) clears and revokes the latch, including pending input. ARM rejects a
second owner and duplicate arming without discarding an event. An exact live
process console capability with USE rights is required for every operation.
Forged, foreign, stale, wrong-type/right and malformed operations fail closed.
There is no user-memory copy-out or extra handle, queue, allocation or process slot.

The serial loop reads bounded input while armed even if the shell is runnable
or sleeping, and routes Ctrl-C to that process-owned latch. Only raw byte 3 triggers interruption while armed: lone/incomplete Escape and
paste-decoder cancellation cannot kill the command. Other keys typed
during an armed pipeline are discarded without echo or command-line editing;
there is no command-time typeahead. The shell arms before native setup, checks
TAKE on every bounded I/O turn (including partial buffered output), and disarms
after cleanup on success, startup failure, interruption, I/O failure and timeout.
A failed control check aborts/reclaims the pipeline; a failed disarm exits the
shell so manager retirement revokes the latch. Cancellation can be deferred until
bounded native setup completes; this is not an interrupt-handler process kill or
a measured latency guarantee.

Interruption uses the shell's actual typed child process handles: cancel pending
stream waits, close boundary ends, kill surviving children, reap all and report
pipeline status 130. Existing process/stream incarnation validation applies;
no numeric PID or logical component stage is used as authority. Exit/fault/kill
and supervised cleanup disarm the latch in `ManagedProcess::revoke_resources`;
replacement starts with a fresh unarmed latch. This does not grant background
children input or terminal mode authority.

Retained regressions:

- `kernel/src/console_interrupt.rs`: unarmed/stale refusal, duplicate-arm event
  preservation, 10,000 coalesced signals and 1,000 arm/cleanup cycles.
- `kernel/src/syscall.rs::tests::console_interrupt_requires_bounded_scalar_shape_and_optional_feature`:
  optional feature negotiation and every reserved scalar argument.
- `kernel/src/console_interrupt_probe.rs`: actual manager/address-space tests for
  authority, exclusive arm exhaustion, ready/sleeping delivery without an input
  wait, consume-once semantics and exact reclamation across kill/replacement and
  injected normal-exit/fault terminal events. These injected terminal events are
  not real CPU-fault execution; the marker states only this scoped fixture result.
- `userspace/shell/src/pipeline_run_tests.rs`: interruption before I/O and with
  partial buffered output, repeat command cleanup and failed control checks.
- `tools/test_pipelines.py`: existing full-pipe/two-wait cancellation plus two
  ordinary `gen | slow | cat` interruptions after actual worker output; each
  survives a lone Escape and emits another exact 80-byte chunk before Ctrl-C,
  each followed by a nonce command, no jobs and exact frame baselines, in normal
  and validation modes. Harness regressions reject missing, duplicate, reordered,
  forged and resource-leaking evidence.

The shell retains its existing eight-page RX/one-page RW limits and all earlier
pipeline scenarios and deadlines. No disk format changes. Rollback selects the
previous matched kernel/runtime/shell bundle; existing ABI 19 calls retain their
numbers and layouts, and older bundles reject feature 64. No remote, physical
hardware, background-job or terminal-mode qualification is inferred.


## October 20 native interruption execution record

The complete `cargo xtask test` passed (exit 0) on clean source
`505b1b1725e0a4b026fe99a59598dd1ef2d0eb44`. It passed 689 Rust tests, 52 Python
harness regressions, the validation/storage/network matrix, independently built
SDK execution, physical allocation rollback, all 52 CPU protection runs across
four feature profiles, normal debug/release/recovery boots, session failure and
recovery, ten scripting cases, both pipeline modes and console write/remount.
The separate focused `cargo xtask test-pipelines` also passed on that clean source.
No pre-existing test, required marker, capacity, deadline or budget was removed,
skipped or relaxed. Later documentation-only changes alter no executable source.

The reference is `genos-q35-tcg-v4`, QEMU 11.1.2/TCG, one admitted CPU and 512 MiB
RAM, with Rust 1.97.0 and pinned firmware. CPU protection records retain their
explicit feature variants. Manifests carry source cleanliness, arguments and
firmware/profile/image/tool hashes; no remote CI or physical-machine result is
claimed.

| Retained local artifact | Scoped result |
| --- | --- |
| `build/pipeline-evidence/1792464245844376000/normal/` | All 122 ordered steps passed. Full-pipe park/cancel begins at `serial.log:236`; ordinary worker output is at `:262` and `:289`, followed in each case by another exact 80-byte chunk after Escape and then Ctrl-C, real child statuses, overall 130, fresh nonce commands and `ps`/`mem`. Total/live/free frames return to `117247/1279/115968` after every scenario. |
| `build/pipeline-evidence/1792464245844376000/validation/` | The same 122 steps passed; the authenticated manager fixture marker is at `serial.log:1242`, the blocked-pipe proof at `:8491`, and ordinary worker output at `:9139` and `:10118`. Exact frame baseline `117158/1281/115877` returns after every scenario. |
| `outputs.json` and `decoded-files.json` in those directories | Independent GFS2 decoding still verifies all prior redirected bytes: OUT/APP exactly 512 bytes, EARLY `abc`, FULL the acknowledged 512-byte prefix. The new interruption cases use console output; they do not replace these file checks. |
| `build/c3-jobs-closeout/full-test-505b1b1.log` | Complete passing suite output, SHA-256 `03f74532b213098ef033cd4d5a4adcb3c327c96e11011dce8be02894280175b6`. Includes all existing cooperative job and pipeline tests. |
| `build/c3-jobs-closeout/evidence-index.json` | 97 passed full-suite manifests plus two passed focused manifests, all on clean `505b1b1`; the separate earlier failed development manifest is retained. Indexes 468 artifacts and verifies 336 manifest-declared artifact hashes. SHA-256 `7f7fca74b31b4d434d5fdcfbb46e06716106102e1de312cc8ec522bda1ec5df5`. |

Normal pipeline serial SHA-256:
`74050daa0bd2e6b46058fc075ba444daa60082f5cb499a376ae68c7d9e1172ab`.
Validation pipeline serial SHA-256:
`82c8702eb774eb972dcaa68bb2f0a22860fc291cdd0f05b39dd41a19d694abc8`.
The validation shell occupies 32,756 RX, 3,962 RW and 2,224 R/NX bytes, inside the
unchanged 32,768/4,096/4,096 limits; normal is 24,548 RX / 3,138 RW / 1,808 R/NX.
In-place console sanitization, bounded byte-sized internal report fields and
shared number formatting recover the space without changing ABI records or
file bytes. The runtime's new unsafe wrapper passes only scalar arguments to the
existing trap; its safety comment records kernel-side capability validation.

Strict Clippy passed for ABI/xtask, kernel library/tests, the validation/fault
kernel binary, runtime and shell library plus normal/validation shell binaries;
`build/c3-jobs-closeout/clippy.log` and `execution-summary.json` retain the commands.
Formatting, Markdown links and dependency directions passed. An additional optional
shell host-test Clippy attempt found three pre-existing `byte_char_slices` style
warnings in unchanged `parser.rs:583`, `:585`, `:591`; no lint or test was disabled.
The actual shell host tests and required shell Clippy targets pass.

Development source `28e364d` reached the new ordinary Ctrl-C case, then its harness
rejected a legitimate runnable child's broken-peer 141 after boundary closure.
That failed transcript remains under `build/pipeline-evidence/1792463076365187000/`.
Commit `505b1b1` distinguishes that case from parked-wait cancellation: running
interruption must include a killed member and no successful child, while the
pre-existing blocked-wait proof still requires two canceled waits and only
130/137 child statuses. Permanent negative harness cases enforce both policies;
the earlier failure was not relabeled passed.

After verification, 1,130,102,784 allocated bytes (1.052 GiB) of rebuildable
compiler output, generated SDK workspaces, initrd and disposable VM images were
removed. All 468 indexed artifact hashes still match; `build/genos-data.img` is
preserved.

This is a bounded native foreground interruption slice. The active controller
still runs one pipeline synchronously; native `jobs`/`fg`/`bg`, authenticated
foreground/background membership and input delegation, real terminal modes and
mode-changing process exit/fault/kill restoration were still implementation work
on that historical source. The console-owner mode slice below supersedes only
its mode API/backend and console-owner retirement portion.
The containing roadmap item stays unchecked/Partial. There is no unavailable
external qualification dependency to label Blocked.


## Native console modes

Optional ABI 19 call 67 / feature 256 exposes
`console_mode(console, operation, bits)`. GET (0, bits zero) returns the current
mode. SET (1, bits 0..3) returns zero. The default is ECHO (1), decoded serial
keys. ECHO controls local input echo and command/pending-line redraw; deliberate
application output still prints. LITERAL (2) delivers each serial byte as
`KEY_CHAR` with its exact byte value, including Escape, Ctrl-C, NUL, CR, LF and
bytes above 127, without escape decoding or CR/LF folding. Literal local echo
prints only ASCII printable bytes, so control bytes do not become terminal
commands. Input decoding remains bounded at sixteen serial reads per turn.
An armed interruption latch retains its existing precedence: it consumes Ctrl-C
and discards other command-time input even in literal mode. This is a serial
input policy, not a POSIX termios implementation or raw PS/2-keyboard contract.

The manager authenticates the exact live console process, console token, registry
kind and USE rights on GET/SET. Nonconsole processes, forged/foreign/stale tokens,
malformed operations/bits and reserved arguments fail before mode mutation. The
first SET saves the baseline and claims a fixed single mode-owner slot keyed by
`ProcessKey { slot, incarnation }`. Repeated changes preserve that snapshot;
another process cannot acquire the slot or arm interruption while it is owned.
A competing keyboard waiter or armed foreign latch prevents SET without mutation.
A foreign process cannot start an input wait or receive serial keys while a mode
owner exists. There are no allocations, additional handles or process slots.
Explicitly setting default bits retains the same owner's claim until retirement.

`terminate_process_at` revokes the pending input destination before releasing the
exact mode owner, then follows normal exit/fault/kill resource reclamation.
Supervised child cleanup applies the same release before revocation/reclaim.
Stale or unrelated retirement cannot restore over a live owner's setting. Common
resource revocation now also clears the retired input block reason. The serial
backend resets escape-decoder/CR state on a mode transition, masks pending input
when echo is disabled, and does not present a cooked prompt during literal waits.
The replacement session starts with the default policy and fresh decoding state.
Validation images retain diagnostic input-event tracing; ECHO is a local serial
editing policy, not a promise that development logs hide input fields. The
noecho/literal-byte execution proof below uses the normal image.

Retained regression inputs and their precise scope:

| Criterion | Production path and test |
| --- | --- |
| Mode values, exclusive capacity, cleanup/reuse | `kernel/src/console_mode.rs` tests all sixteen successive mode combinations, invalid bits, foreign/stale identities and 1,000 cleanup/reuse cycles. |
| ABI admission | `kernel/src/syscall.rs::tests::console_modes_require_optional_feature_and_bounded_scalar_shape` checks feature negotiation, all four modes and malformed/reserved arguments. |
| Live authority, input isolation and reclamation | `kernel/src/console_mode_probe.rs` exercises actual manager/address spaces, forged/foreign/stale/wrong-kind/right/nonconsole denial, competing waiter/latch exhaustion, exact input delivery and real kill/reuse. Its exit/fault terminal events are injected; they are not CPU execution evidence. Validation requires `CONSOLE_MODE_READY authenticated=true exclusive=true lifecycle=true reclaimed=true`. |
| Real serial byte/echo behavior and console-owner retirement | `tools/test_console_modes.py` builds one immutable-source normal-image fixture using production mode syscalls and serial/retirement code. It tests cooked noecho, seven exact literal bytes, explicit restoration, actual Ring 3 exit, CPU `ud2`, manager kill, replacement mode GET/input, nonce commands and identical frame accounting. The kill fixture calls the production manager kill; mode state/decoder/cleanup are unpatched. |
| Evidence rejection | `tools/test_console_modes_harness.py` rejects missing/duplicate/reordered records, forged values/nonces, leaked hidden commands/raw bytes, wrong CPU-fault identity and frame leaks. |

Run `cargo xtask test-console-modes` on clean committed source. It is also part of
`cargo xtask test`; the existing pipeline tests, budgets and deadlines remain.
The new runtime wrapper introduces only a scalar trap with a documented capability
boundary; no disk or existing ABI layout changes. Rollback uses the previous
matched kernel/runtime bundle; applications must negotiate feature 256, and
older kernels reject the new call. The [mode ADR](adr/0025-console-mode-ownership.md)
records this bounded contract.

This slice does **not** complete C3. `jobs`/`fg`/`bg` for active native pipelines,
integration of the resumable pump into interactive group dispatch, authenticated
foreground/background membership,
input/mode delegation, interruption preserving independently executing background
work, and delegated mode-owner retirement with live siblings remain implementation
work. Those dependencies are available in this repository, so the item remains
**Partial**, not Blocked. Neither fixture commands nor the cooperative component
operations are advertised as active interactive job-control commands.


## October 20-21 console-mode execution record

The complete `cargo xtask test` passed with exit 0 on clean implementation source
`e29031fa40d4d42029689c0639c7df83fc452a44`. The retained
[full output](evidence/c3-console-modes/full-test.txt) and
[summary](evidence/c3-console-modes/summary.json) record 811 Rust host tests,
89 Python harness regressions, all 188 CPU mapping-access cases across four
feature profiles, the validation/storage/network matrix, SDK execution, physical
allocation rollback, normal debug/release/recovery boots, session failure and
recovery, recovery transfer, ten scripting cases, both pipeline modes, the new
console-mode workflow, four power cases and console write/remount. No existing
test, marker, capacity, headroom threshold or deadline was deleted, skipped or
relaxed. The later evidence/documentation commit changes no executable source.

The reference is `genos-q35-tcg-v4`, QEMU 11.1.2/TCG, one admitted CPU and 512 MiB
RAM, Rust 1.97.0 on the ARM macOS host, and the pinned firmware/profile hashes in
the manifests. Protection leaves carry their explicit CPU feature variants.
No KVM, physical hardware, remote CI or native background-job result is claimed.

| Criterion slice | Retained local evidence |
| --- | --- |
| Native mode authority, single-owner exhaustion, foreign input/latch denial, stale replacement and cleanup | [Manager validation manifest](evidence/c3-console-modes/validation-manager/manifest.txt) and [serial](evidence/c3-console-modes/validation-manager/serial.log), marker at line 1573. The real manager probe covers all four modes; injected exit/fault terminal events remain labeled fixtures. |
| Real serial noecho and exact byte delivery | [Normal fixture manifest](evidence/c3-console-modes/native/manifest.json), [fixture patch](evidence/c3-console-modes/native/fixture.patch) and [serial](evidence/c3-console-modes/native/serial.log), lines 64-80. Exact bytes 27, 3, 13, 10, 0, 127 and 255 are acknowledged in order. The harness preserves raw CR and rejects extra raw LF framing. |
| Actual mode-changing console-owner exit, CPU fault and manager kill | The same native serial at lines 95-151 retains the three real terminal paths, replacement GET=1 and nonce commands. The CPU record at line 115 is Ring 3 vector 6. The kill fixture calls production `ProcessManager::kill`; it does not inject terminal state or change mode cleanup. |
| Exact resources and continued input | Native serial frame records at lines 53, 85, 104, 124 and 144 all return total/live/free to `117251/1279/115972`; every retirement is followed by usable replacement input and a nonce. |
| Existing whole-foreground-pipeline interruption and cleanup | [Normal transcript](evidence/c3-console-modes/pipelines/normal/serial.log) and [validation transcript](evidence/c3-console-modes/pipelines/validation/serial.log), with their manifests, saved-byte decoding and output records. Both retain all 122 ordered steps; these do not prove background membership/preservation. |
| Unchanged privilege-stack budget | [Passing network manifest](evidence/c3-console-modes/network-stack/manifest.txt) and [serial](evidence/c3-console-modes/network-stack/serial.log) line 4173 report 60,976 touched / 4,560 remaining of 65,536 bytes, above the unchanged 4,096-byte minimum. [Focused network output](evidence/c3-console-modes/focused-network.txt) also passed with and without its deterministic server. |

The [manifest index](evidence/c3-console-modes/full-suite-manifests.json) retains
279 passed records on this source, including 48 aggregate protection records,
188 protection profile leaves and two separately passed focused-network records.
These are manifest counts, not 279 independent boots. The
[origin map](evidence/c3-console-modes/artifact-origins.json) identifies the original
paths of copied C3 transcripts; unrelated full-suite raw files are not all retained.
[SHA-256 hashes](evidence/c3-console-modes/SHA256SUMS.json) cover every retained file
other than the hash index itself.

Development failures remain under `evidence/c3-console-modes/development/`:
a fixture signed-field compile error, rejected noecho prompt framing, rejected
kill-render ordering, the exhaustive ABI feature-list mismatch and the actual
network stack-budget failure on `d09aba1`. The new event/context construction
initially increased every syscall's debug frame. `e29031f` isolates it in a
noninlined helper; recorded network privilege-stack high-water use fell from
61,520 to 60,976 bytes. Stack capacities and the required margin remain unchanged. Failed records were not relabeled passed.

[Supplemental checks](evidence/c3-console-modes/supplemental-checks.txt) pass
formatting, Markdown links, kernel dependency directions and strict Clippy for
ABI/xtask, the kernel library, validation/fault kernel binary and runtime.
The optional kernel-library **test** Clippy target still reports eleven
`drop_non_drop` warnings in unchanged `storage_device_tests.rs`/`storage_tests.rs`;
their blobs match baseline `ae7d932`. The canonical lexical unsafe inventory
also remains nonpassing for inherited drift plus this slice's source changes.
Its global generated file was left for integration reconciliation; the
[new scalar trap review](evidence/c3-console-modes/unsafe-review.json) retains its
one new unsafe site and the current drift paths. Neither supplemental failure
was suppressed or called green, and neither is a failed `cargo xtask test`.

C3 remains **Partial**. All outstanding group-control criteria are implementation
work available in this repository, not an unavailable host qualification.

After the final full test and supplemental checks, cleanup removed 1,720,442,880
allocated bytes (1.602 GiB) of regenerable `target/` and `build/` output. The
normal VM volume `build/genos-data.img` was preserved unchanged (SHA-256
`8652563df5a99f356c0f50526559640df4fed92409724b425cdaf8bff3548dc7`).
All 56 tracked evidence hashes still matched after cleanup; the only remaining
`build/` entry is that volume. No source or session data was deleted.

## Resumable native pipeline runner

`userspace/shell/src/pipeline_run.rs::Job` now owns admitted child, stream and
file handles across `start`, `step` and `interrupt`. The active foreground `run`
wrapper drives this same implementation. Startup does not retain the plan or its
command-line storage. Each controller retains its own 128-byte input and 80-byte
output staging buffers, including the exact acknowledged output offset.

A step checks interruption before I/O and performs at most one file read, source
write, sink read and output acknowledgement, followed by at most three child
status/reap attempts. Terminal cleanup closes up to four controller endpoints,
kills/reaps up to three outstanding children, then closes up to two files. These
bounds count backend calls, not host-time latency: native file syscalls can wait
for acknowledged VFS work. `step` never calls `Backend::pause`; its caller yields
between turns. The existing active wrapper still sleeps one tick between turns.
The 4,096-turn deadline is cumulative across resumptions and still returns 124.
Short output acknowledgements consume additional turns rather than monopolizing
one turn; exact bytes and acknowledged prefixes survive those resumptions.

Explicit interruption cancels outstanding waits and retires the whole pipeline
without another pump turn or scheduling tick. Admission/I/O failures perform the
same close-before-kill/reap cleanup. Drop handles abandonment and retains the
bounded second cleanup attempt after a failed close/reap. Completed controls are
callback-free and return the same report; persistent cleanup failure remains
status 2, not a successful reclamation result.

The private fixed field layout keeps frequently accessed cursors beside handles
so the native shell fits its unchanged text budget. The parser tracks the output
stage during its existing scan instead of scanning all stages again; malformed
input and error precedence remain tested. No ABI, storage format, process/handle
capacity, linker ceiling or test deadline changes. Rollback selects the preceding
matched shell image; this slice adds no negotiated interface.

The permanent host regressions in `pipeline_run_tests.rs` are:

- `resumable_jobs_interleave_without_losing_partial_output_or_yielding_in_step`:
  two independent fixtures progress between caller turns, with exact bytes and
  at most one output attempt per step. This is not a shared native manager proof.
- `explicit_interrupt_retires_full_pipe_without_another_scheduler_tick` and
  `interrupt_and_output_errors_discard_only_unacknowledged_partial_output`:
  full-pipe/partial-output cancellation, malformed/zero/failed acknowledgements,
  retained acknowledged prefixes and exact resource retirement.
- `dropping_resumable_jobs_reclaims_full_pipes_and_partially_acknowledged_output`:
  abandoned jobs release all endpoints, children and files.
- `resumable_deadline_is_cumulative_and_completion_controls_are_immutable`:
  exactly 4,096 admitted turns, no hidden yield, deadline cleanup and no repeated
  callbacks after terminal reports.
- `resumable_start_failure_is_clean_before_any_step_and_cannot_be_interrupted`:
  failed startup leaves no resources or control work before the first step.

### October 27 resumable-runner execution record

On clean committed source `f62220ccb26cd783126fbd5162d434b6a638f214`,
`~/.genos-codex/fulltest cargo xtask test-pipelines` passed the twelve harness
regressions and both normal/validation QEMU workflows. Each completed all 122
ordered steps, fresh nonce prompt commands, per-case exact frame baselines,
ordinary/parked Ctrl-C interruption and independently decoded redirected bytes.
The existing 90-second budgets, checks, capacities and deadlines are unchanged.
This uses QEMU 11.1.2/TCG on ARM macOS, Rust 1.97.0 and the matched
`genos-q35-tcg-v4` profile; the manifests retain exact firmware/profile hashes.

| Result | Retained local evidence |
| --- | --- |
| Native normal and validation foreground regression | [Test output](evidence/c3-job-pump/pipeline-test.txt), [normal manifest](evidence/c3-job-pump/pipelines/normal/manifest.json), [normal serial](evidence/c3-job-pump/pipelines/normal/serial.log), [validation manifest](evidence/c3-job-pump/pipelines/validation/manifest.json) and [validation serial](evidence/c3-job-pump/pipelines/validation/serial.log); decoded file bytes/hashes and outputs are alongside them. These prove the new pump in the active foreground wrapper, not native background groups. |
| Interleaving, negative/exhaustion/deadline/drop/interrupt cases | [Clean-source host result](evidence/c3-job-pump/qualified-host-result.json) and [all 70 shell tests](evidence/c3-job-pump/qualified-host-tests.txt) on `2dc332a`, whose executable sources match `f62220c`. Fourteen runner tests include six new resumable cases. |
| Fixed shell image budgets | Normal RX/RW/R-NX: 26,340 / 3,322 / 2,504 bytes; validation: 32,676 / 4,066 / 2,296, within unchanged 32,768 / 4,096 / 4,096 ceilings. The manifests above retain layout and ELF hashes. |
| Caller and metadata checks | [Strict library Clippy](evidence/c3-job-pump/clippy.txt) and [caller-context review](evidence/c3-job-pump/caller-review.txt); formatting, documentation links, 89 kernel ownership records, 719 unsafe-site records and the F7.2 map pass. No unsafe site was added. |

**The complete suite did not pass.** The first full attempt on `2dc332a` rejected
stale F7.2 source binding for the changed runner test file. All 70 host tests were
then rerun on that clean commit and the six existing proof obligations rebound
to the fresh execution; none was dropped or weakened. The
[initial rejection](evidence/c3-job-pump/development/full-test-2dc332a.txt) remains.

The next locked full attempt on `f62220c` passed the host gates, including 759
kernel, 70 shell and 137 build-tool tests, then expired at the existing 30,000-ms
serial-input deadline before issuing the challenge. An unchanged focused retry
failed the same gate. The failure is before the shell command/pipeline path,
during existing process-quota validation. Kernel, bootloader and build-tool
sources are unchanged from the base; the [summary](evidence/c3-job-pump/summary.json)
records selected identical caller/gate hashes. No specific host-load or thermal
cause is established.

The clean original base `e98ad27e5002b548e065832c8eba064522276abd`, freshly extracted
into a disposable source fixture with shared Cargo target/cache, also failed the
same unchanged gate before the challenge. Its [result](evidence/c3-job-pump/development/baseline-result.json),
[manifest](evidence/c3-job-pump/development/baseline-serial-input/manifest.txt) and
[raw serial](evidence/c3-job-pump/development/baseline-serial-input/serial.log)
retain original source identity, clean-before/after state and identical reference
profile. This reproduction supports retaining the commits under the task's
unrelated-environment-failure exception; it does not convert a deadline failure
into a complete-suite pass. The [full output](evidence/c3-job-pump/development/full-test-f62220c.txt),
[full-run serial failure](evidence/c3-job-pump/development/full-serial-input/manifest.txt)
and [focused retry](evidence/c3-job-pump/development/focused-serial-input/manifest.txt)
remain failed evidence. A fresh complete pass in an environment meeting that
unchanged deadline remains unqualified.

[Artifact origins](evidence/c3-job-pump/artifact-origins.json) and
[SHA-256 hashes](evidence/c3-job-pump/SHA256SUMS.json) cover the retained records.

Remaining C3 criteria: active pipeline records and interactive `jobs`/`fg`/`bg`
dispatch; authenticated foreground/background process membership; exclusive
keyboard/serial input and mode delegation; scheduler execution proving that
foreground interruption preserves independent background work; and delegated
mode-owner exit/fault/kill restoration while siblings or another job remain
live. All are local implementation work. The pump removes one dependency but
neither closes the containing item nor establishes an external blocker.
