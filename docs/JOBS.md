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
| `step` | Poll every live stage once, including background jobs; return terminal ownership after foreground completion |
| `interrupt` | Stop the entire foreground pipeline with status 130; leave background jobs untouched |
| `kill` | Stop the named whole pipeline with status 137, including a background pipeline |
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
foreground logical job may request a mode change. Backgrounding saves the job
mode. Backgrounding, foreground completion, interrupt, kill and drop all revoke
job input before restoring the saved shell mode. A background job's exit/kill
cannot disturb a different foreground owner. Completion means the whole pipeline
has finished; an individual stage's exit closes its pipe ends but does not by
itself return the terminal while siblings remain active.

## Retained local tests and remaining work

`cargo test --offline -p kernel --lib jobs::tests` runs nine tests covering:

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

`cargo test --offline -p kernel --lib pipeline::tests` additionally retains a
whole-pipeline kill test proving zero live streams, empty handle registries,
preserved finished-stage status and exactly-once stop hooks. The backend fixture
checks controller ownership and mode state; it is not a serial prompt or hardware
terminal. These host tests do not prove that a real prompt returns in QEMU.

Remaining: C1 native spawn/stream grants and scheduler integration, mapping exact
process incarnations to jobs, authenticating terminal changes, stage-death and
mode-owner cleanup in the process manager, a real terminal backend and mode API,
active shell command/parser integration, Ctrl-C routing even while the shell is
waiting for a job, and retained Ring 3/QEMU prompt-return and resource-reclamation
transcripts for stuck/killed pipeline stages. No public ABI or disk format changes.
Rollback removes this module/export and the pipeline termination extension;
no data migration is needed.
