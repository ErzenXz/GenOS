# Foreground native pipelines (C3)

The active Ring 3 shell admits input `<`, truncate output `>` and append `>>`
with one to three native stages separated by `|`. For example:

```
cat < /USER/IN | slow | cat > /USER/OUT
cat < /USER/HALF >> /USER/OUT
gen | cat | take > /USER/FIRST
```

The installed, independently SDK-built `PIPE.APP` provides `cat` (byte relay),
`slow` (one byte and one timer-tick sleep per read), `take` (forward three bytes,
then exit), and `gen` (1,024 repeating lowercase alphabet bytes). Diagnostic
workers `die` and `fault` sleep 100 ticks without consuming input, then exit 7 or
execute Ring 3 `ud2`; `hold` sleeps without I/O. `gen | cat | hold` fills the
upstream pipes and parks both writers. Once the shell observes their real
process states it prints `pipeline parked` and waits for Ctrl-C. It cancels the
two stream waits, closes its ends, kills any surviving children and reaps all
three. Whole-pipeline cancellation returns 130; each child's actual 130/137
status is printed. This is the blocked-cancellation workflow; general
foreground/background ownership and interruption remain the next C3 job item.

Admission is at most 80 printable ASCII bytes. Only unquoted/unescaped operators
select pipeline dispatch; ordinary quoted/escaped literal operators keep the
plain command parser's meaning. Pipeline plans reject quotes, escapes, control
bytes, empty segments/targets, duplicate/interior redirects, semicolons,
ampersands and excess stages. The shared parser still admits four stages for
the separate cooperative component; active execution rejects a fourth before
opening files or starting children. Commands have no arguments in this bounded
pipeline interface. Other executable names are resolved by the installed-program
registry; only programs using the stream startup convention compose here.
Existing `head`/`wc`/`hex` path commands keep their separate file interface.

## Ownership, startup and cleanup

`userspace/shell/src/pipeline_run.rs` owns the foreground controller; its
`pipeline_native.rs` backend uses real [C1 streams](STREAMS.md), the VFS and typed
process capabilities. Existing budgets remain four process slots, three child
handles per owner, four stream ends per process, eight 32-byte pipes globally,
one shell data page and eight shell text pages. The shell keeps source/sink ends
and incrementally allocates the next connecting pair, then atomically moves the
child's reader/writer. At most four ends belong to the shell, including setup;
three stages use four pipes, including source and sink.

Optional ABI 19 feature 16 (`USER_FEATURE_PIPELINES`) adds call 63,
`pipeline_spawn(supervisor, executable, argument, reader, writer)`. The argument
is one owned nonempty printable string of at most 64 bytes. Existing call 55 is
unchanged. The two distinct caller-owned, correctly oriented stream capabilities
must be live and have no pending wait. Complete caller incarnation, request,
executable, argument and stdio identity are revalidated on deferred completion.
ELF/startup copy and process-handle admission precede the exclusive stream move;
only then does the child become runnable. Entry receives token, argument pointer,
length, reader and writer in the C ABI registers RDI/RSI/RDX/RCX/R8. No numeric
handle alone grants authority. There is no stream stderr grant or general C1
argument/environment/budget record in this narrower adapter; the complete
[native coordinator request](NATIVE_SPAWN.md) remains a separate item.

All children finish before normal pipeline completion; the last child's status
wins, without pipefail. `pipeline stages=...` prints individual outcomes followed
by `pipeline status=N`. Earlier nonzero exit/fault can accompany final status 0;
`gen | cat | die` instead returns its last-stage 7.
Failed native startup reports the one-based failed position and 125, closes all
controller ends and kills/reaps previously published children. Invalid syntax or
stage budget returns 125 before acquisition. VFS/I/O failure returns 2, deadline
exhaustion 124. The live console now consumes at most four ready runtime batches per hardware
tick, stopping on an idle batch. Each batch is consumed before the next
dispatch, so deferred requests and event capacities are unchanged; existing
round-robin selection still chooses each ready process. The controller performs
bounded work and sleeps one tick between turns; a 4,096-turn I/O deadline retires unfinished children. The explicit hold
workflow intentionally waits for foreground keyboard input outside that I/O
deadline. No test removes an
existing timeout or budget. Early consumer exit closes both ends through normal
manager cleanup: downstream drains to EOF, upstream gets broken peer (141).

Input and output use the actual confined VFS rights and errors. Output opens
READ|WRITE; truncate clears it, append reads to EOF before writing. Each file
write uses the existing acknowledged snapshot path. Setup is not a file
transaction: truncation and successful prefixes remain visible if a later launch
or write fails, like ordinary shell redirection. The 512-byte VFS file ceiling
still applies; oversized output returns 2 and retains the acknowledged prefix.
Console output is sanitized to printable records; files retain exact bytes.
An 80-byte output staging buffer coalesces small reads before snapshot writes;
status polling waits for the current partial record to drain. The pinned shell
build outlines repeated code sequences and packs immutable message bytes in
spare private RW/NX data-page space. Rust exposes no mutable message references;
this is data-page placement, not hardware read-only protection. The process
header remains first. The eight-text/one-data-page linker and ELF checks remain
unchanged. ABI file/status/input copy-outs use the shell's mapped data fields. Every opened
handle is closed, including failed output preparation; cleanup closes controller
ends before killing/reaping children. Exit/fault/kill revoke each child's stream
ends and parked requests in the existing manager hook. Stale child capabilities
cannot name a later incarnation. Drop provides a bounded second cleanup attempt
for a failed close/reap in a backend; persistent syscall failure is an error,
not a successful reclamation claim.

## Acceptance checklist and retained evidence

This checklist expands the two adjacent C3 pipeline roadmap items. Permanent
regression sources are retained; the close-out execution record below must name
the clean tested commit before these workflow checkboxes are closed.

| Criterion | Retained implementation and regression evidence |
| --- | --- |
| [ ] Application redirection with real VFS and rights/error mapping | `pipeline_native.rs` uses file open/read/write/truncate; `tools/test_pipelines.py` verifies exact slow-transfer, truncate and append results with an independent checksum-validating GFS2 decoder after host stop. Denied `/MEMORY.STATUS` output, directory/missing input and 512-byte output exhaustion return errors and exact frame baselines. |
| [ ] Active multi-stage execution over C1 streams and native grants | `pipeline_run.rs`, call 63 and `PIPE.APP` execute three actual native children; the same QEMU harness exercises three stages/four pipes. Four-stage active admission is rejected before acquisition. Controller host tests verify the four-end owner ceiling and every pair/spawn exhaustion point. |
| [ ] Defined last-stage status and visible outcomes | Real `gen | die | cat` yields `141,7,0`, and fault yields `141,134,0`; pipeline status remains 0. Early take yields `141,141,0`. Host `three_native_stages_retain_partial_bytes_and_four_parent_endpoint_ceiling` verifies exact partial transfers. |
| [ ] Partial startup failure and cleanup | QEMU fails each of the three executable lookup positions, then checks a unique prompt command, no jobs and unchanged frame counters. `pair_and_spawn_exhaustion_roll_back_every_boundary` tests all four pair and three spawn cutoffs; `io_admission_count_and_lifecycle_errors_retire_every_resource` covers VFS/count/lifecycle failures and bounded cleanup retry. |
| [ ] Transfers larger than every pipe with slow and early consumers | QEMU transfers exactly 512 bytes through all four 32-byte pipes with `slow`, independently checks recovered file bytes, and proves three-byte early output and upstream 141. Existing kernel cooperative tests transfer 1,024 bytes sixteen times and exercise all three internal pipes of four-stage jobs. |
| [ ] Actual peer process death while neighbors are blocked | The real `die` and `fault` middle workers stop consuming; the controller requires two WAITING neighbors and the sleeping middle peer, emits one `pipeline peer parked`, then observes actual exit/fault; authenticated manager exit/fault cleanup wakes both neighbors. Harness requires the actual vector-6/CPL-3 exception record and final child statuses, then a fresh prompt command and resource baseline. |
| [ ] Cancellation while scheduler-blocked | `gen | cat | hold` observes two WAITING writers and one SLEEPING sink before accepting Ctrl-C. Harness requires exactly two successful stream wait cancellations, child terminal statuses and overall 130. Host `parked_pipeline_cancellation_counts_only_two_waits_and_deadline_reclaims` also proves cancellation and bounded deadline cleanup. |
| [ ] Prompt returns without deadlock after each scenario | The harness fences every positive, early/death/cancel, denied-input/output, overflow and partial-launch case with a distinct nonce `echo`, `ps` and exact before/after `mem` frame counters. It runs normal and validation images under a 90-second per-boot deadline. Its omission/forgery/order/leak regressions prevent synthetic completion. |
| [ ] Native startup negative/exhaustion/rollback | `stored_program_probe::pipeline_stdio` retains invalid/busy/wrong-direction grants, forged stdio completion, unavailable task, failed startup copy, late registry exhaustion, exact queued-byte grants and terminal cleanup. Memory validation exhausts every physical allocation cutoff, requiring `PIPELINE_SPAWN_ROLLBACK allocation_cutoffs=true reclaimed=true`; normal validation requires `PIPELINE_SPAWN_READY atomic=true denied=true startup=true reclaimed=true`. ABI/syscall tests reject malformed shapes and unsupported features. |

## Current close-out execution record

Implementation and targeted host checks are present. The first committed
normal pipeline run on `a414ad8` passed the slow transfer, truncate/append, early
exit and real middle exit/fault proofs, then reached the unchanged 90-second
deadline before the remaining scenarios. The bounded live-dispatch burst fixes
the measured one-event-per-tick bottleneck; no scenario or deadline was removed
or relaxed. The normal and validation pipeline gates then passed all 106 steps
per image on clean `6a909e3`. Its full suite reached memory validation, where an
incorrect probe feature guard omitted the required positive-startup proof after
allocation rollback. The retained failed memory manifest records guest readiness
at 28,172 ms; it is a missing-proof defect, not an environmental timeout. The
follow-up runs the positive proof from a fresh donor after proving the cutoff
fixture has zero live streams/processes, and adds omission/order/forgery marker
regressions. The complete committed-source `cargo xtask test` are pending in this close-out commit;
the roadmap remains unchecked until those results are retained. The native
spawn/probe and pipeline harness are included in that full gate.

New focused commands:

```
cargo test --offline -p genos-shell --lib pipeline
cargo test --offline -p xtask programs::pipe_io
python3 -m unittest discover -s tools -p test_pipelines_harness.py
cargo xtask test-pipelines
```

The four-stage cooperative executor and `pipeline_redirect.rs` remain their
previous host-tested component APIs; active execution uses native children and
the VFS backend above. This adds an optional application feature with no existing
ABI record or disk-format change. Rollback selects the previous matched
kernel/runtime/worker/shell bundle and restarts processes; live grants do not
migrate. No physical-machine, sustained-load or remote-CI result is claimed.

## Historical cooperative component evidence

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

Historical remainder at that component-only commit (superseded by the active
implementation above): shared userspace/runtime placement or native spawn integration,
actual VFS redirect backend and rights/error mapping, integration with existing
C1 syscalls and grants,
process scheduler parking/wake, process death and blocked-wait cancellation,
interactive dispatch, exit-status display, and QEMU transcripts proving transfers,
partial-launch rollback and a subsequent prompt command without deadlock.
There is no public ABI or disk-format change. Reverting these modules and their
library declarations requires no data migration.
