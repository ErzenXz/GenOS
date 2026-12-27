# Foreground native pipelines (C3)

**Implemented, local reference-VM evidence.** Both assigned pipeline criteria are
closed within the bounds below. The complete suite passed on the historical
pipeline branch source below;
that run does not qualify the merged source or the ABI reassignment. No remote
integration or whole-C3 completion is claimed.

The active Ring 3 shell admits input `<`, truncate output `>` and append `>>`
with one to three native stages separated by `|`. For example:

```
cat < /USER/IN | slow | cat > /USER/OUT
cat < /USER/HALF >> /USER/OUT
gen | cat | take > /USER/FIRST
```

The normal shell also routes `upper`, `lower` and `match TEXT` through
`PIPE.APP`. Case conversion changes ASCII letters only. Matching is literal,
case-sensitive and line based. The stage accepts up to 64 bytes including
`match `, trims surrounding spaces from the pattern and preserves each selected
line's LF or unterminated ending. A line exceeding 512 bytes before LF returns
stage status 2. Earlier writes can already be visible. See the
[background example](TERMINAL.md#using-the-normal-shell).

The installed, independently SDK-built `PIPE.APP` provides `cat` (byte relay),
`slow` (one byte and one timer-tick sleep per read), `take` (forward three bytes,
then exit), and `gen` (1,024 repeating lowercase alphabet bytes). Diagnostic
workers `die` and `fault` sleep 100 ticks without consuming input, then exit 7 or
execute Ring 3 `ud2`; `hold` sleeps without I/O. `gen | cat | hold` fills the
upstream pipes and parks both writers. Once the shell observes their real
process states it prints `pipeline parked`. The [native interrupt latch](JOBS.md#native-foreground-interruption)
also accepts Ctrl-C during ordinary running pipelines, independently of a parked
input syscall. It cancels the
two stream waits, closes its ends, kills any surviving children and reaps all
three. Whole-pipeline cancellation returns 130; each child's actual 130/137
status is printed. The normal shell also supports [foreground input delegation
and background records](JOBS.md#normal-shell-background-pipelines). Those
extensions pass in the [reference guest boots](VERIFICATION.md#december-27-reference-boots).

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
process capabilities. The shell can own eight child handles across nine global
process slots. One pipeline uses up to three children. Other limits include
four stream ends per process, eight 32-byte pipes globally,
one writable shell data page and eight executable shell text pages. The merged
shell also occupies the existing image slot at `0x400000001000` with one R/NX
constant page; the image arena and stack guard are unchanged. The shell keeps source/sink ends
and incrementally allocates the next connecting pair, then atomically moves the
child's reader/writer. At most four ends belong to the shell, including setup;
three stages use four pipes, including source and sink.

Optional ABI 19 feature 32 (`USER_FEATURE_PIPELINES`) adds call 64,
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
[native coordinator request](NATIVE_SPAWN.md) is separately implemented as
feature 16/call 63. The pipeline branch previously assigned feature 16/call 63;
the merge moves the narrower adapter to feature 32/call 64 to preserve both
contracts. Feature negotiation rejects an unsupported matched-bundle interface.

All children finish before normal pipeline completion; the last child's status
wins, without pipefail. `pipeline stages=...` prints individual outcomes followed
by `pipeline status=N`. Earlier nonzero exit/fault can accompany final status 0;
`gen | cat | die` instead returns its last-stage 7.
Failed native startup reports the one-based failed position and 125, closes all
controller ends and kills/reaps previously published children. Invalid syntax or
stage budget returns 125 before acquisition. VFS/I/O failure returns 2, deadline
exhaustion 124. The live console consumes at most four ready runtime batches per
hardware timer change or delivered input event, stopping on an idle batch. A key
that has woken its owning process does not wait for another tick before dispatch;
input uses the current clock and does not advance timer deadlines.
Each batch is consumed before the next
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
or write fails, like ordinary shell redirection. The 1 MiB persistent file ceiling
still applies; oversized output returns 2 and retains the acknowledged prefix.
Console output is sanitized to printable records; files retain exact bytes.
An 80-byte output staging buffer coalesces small reads before snapshot writes;
status polling waits for the current partial record to drain. The pinned shell
build outlines repeated code sequences and packs immutable message bytes in
spare private RW/NX data-page space. Rust exposes no mutable message references;
this is data-page placement, not hardware read-only protection. The process
header remains first. The merged layout separates read-only constants into the existing low image
slot, with an additional 4,096-byte R/NX ceiling. The 32,768-byte executable and
4,096-byte writable ceilings remain enforced by the linker and ELF checks; this
uses one more mapped image page than the historical two-segment shell. ABI file/status/input copy-outs use the shell's mapped data fields. Every opened
handle is closed, including failed output preparation; cleanup closes controller
ends before killing/reaping children. Exit/fault/kill revoke each child's stream
ends and parked requests in the existing manager hook. Stale child capabilities
cannot name a later incarnation. Drop provides a bounded second cleanup attempt
for a failed close/reap in a backend; persistent syscall failure is an error,
not a successful reclamation claim.

## Acceptance checklist and retained evidence

This checklist expands the two adjacent C3 pipeline roadmap items. Permanent
regression sources and the local artifacts below bind every checked criterion
to the clean tested commit and its reference profile.

| Criterion | Retained implementation and regression evidence |
| --- | --- |
| [x] Application redirection with real VFS and rights/error mapping | `pipeline_native.rs` uses file open/read/write/truncate; `tools/test_pipelines.py` verifies exact slow-transfer, truncate and append results with an independent checksum-validating GFS2 decoder after host stop. Denied `/MEMORY.STATUS` output, directory/missing input and 512-byte output exhaustion return errors and exact frame baselines. |
| [x] Active multi-stage execution over C1 streams and native grants | `pipeline_run.rs`, call 64 and `PIPE.APP` execute three actual native children; the same QEMU harness exercises three stages/four pipes. Four-stage active admission is rejected before acquisition. Controller host tests verify the four-end owner ceiling and every pair/spawn exhaustion point. |
| [x] Defined last-stage status and visible outcomes | Real `gen | die | cat` yields `141,7,0`, and fault yields `141,134,0`; pipeline status remains 0. `gen | cat | die` yields `141,141,7` and overall 7. Early take yields `141,141,0`. Host `three_native_stages_retain_partial_bytes_and_four_parent_endpoint_ceiling` verifies exact partial transfers. |
| [x] Partial startup failure and cleanup | QEMU fails each of the three executable lookup positions, then checks a unique prompt command, no jobs and unchanged frame counters. `pair_and_spawn_exhaustion_roll_back_every_boundary` tests all four pair and three spawn cutoffs; `io_admission_count_and_lifecycle_errors_retire_every_resource` covers VFS/count/lifecycle failures and bounded cleanup retry. |
| [x] Transfers larger than every pipe with slow and early consumers | QEMU transfers exactly 512 bytes through all four 32-byte pipes with `slow`, independently checks recovered file bytes, and proves three-byte early output and upstream 141. Existing kernel cooperative tests transfer 1,024 bytes sixteen times and exercise all three internal pipes of four-stage jobs. |
| [x] Actual peer process death while neighbors are blocked | The real `die` and `fault` middle workers stop consuming; the controller requires two WAITING neighbors and the sleeping middle peer, emits one `pipeline peer parked`, then observes actual exit/fault; `death_observation_is_one_shot_and_requires_both_neighbors_parked` rejects incomplete/repeated host observations; authenticated manager exit/fault cleanup wakes both neighbors. Harness requires the actual vector-6/CPL-3 exception record and final child statuses, then a fresh prompt command and resource baseline. |
| [x] Cancellation while scheduler-blocked | `gen | cat | hold` observes two WAITING writers and one SLEEPING sink before accepting Ctrl-C. Harness requires exactly two successful stream wait cancellations, child terminal statuses and overall 130. Host `parked_pipeline_cancellation_counts_only_two_waits_and_deadline_reclaims` also proves cancellation and bounded deadline cleanup. |
| [x] Prompt returns without deadlock after each scenario | The harness fences every positive, early/death/cancel, denied-input/output, overflow and partial-launch case with a distinct nonce `echo`, `ps` and exact before/after `mem` frame counters. It runs normal and validation images under a 90-second per-boot deadline. Background job control runs in a second boot of the normal image with the same deadline. Its omission/forgery/order/leak regressions prevent synthetic completion. |
| [x] Native startup negative/exhaustion/rollback | `stored_program_probe::pipeline_stdio` retains invalid/busy/wrong-direction grants, forged stdio completion, unavailable task, failed startup copy, late registry exhaustion, exact queued-byte grants and terminal cleanup. Memory validation exhausts every physical allocation cutoff, requiring `PIPELINE_SPAWN_ROLLBACK allocation_cutoffs=true reclaimed=true`; normal validation requires `PIPELINE_SPAWN_READY atomic=true denied=true startup=true reclaimed=true`. ABI/syscall tests reject malformed shapes and unsupported features. |

## October 20 C3 close-out

The complete `cargo xtask test` passed (exit 0) on clean source
`6af5440b674f43fd206c84b0898e394e8d99e6c5`, using Rust 1.97.0, QEMU 11.1.2,
the pinned firmware and `genos-q35-tcg-v4`. The CPU protection manifests retain
their explicitly declared feature variants. Later documentation-only changes do
not alter that executable source. This is historical branch evidence, preceding
the combined C1/C3 source and pipeline ABI reassignment. No remote run or
physical-machine result is claimed.

The full run passed 661 Rust host tests, 50 Python harness regressions, all 52
individual CPU protection runs and 14 group summaries, the validation/storage/
network/memory matrix, normal debug/release and recovery boots, session failure
and recovery workflows, ten scripting cases, both pipeline modes and the
existing console write/remount qualification. The focused memory gate also
passed on the same clean source. No pre-existing test, required marker, timeout,
capacity or qualification budget was removed, skipped or relaxed.

| Pipeline artifact | Retained result |
| --- | --- |
| `build/pipeline-evidence/1792459649186100000/normal/` | Passed 106 ordered steps; frame baseline total/live/free `117264/1278/115986` is restored after every case. `serial.log:72` starts the slow-transfer result; `:164` proves blocked neighbors before exit, `:211` before fault, `:238` two canceled waits, `:262`, `:285`, `:308` failed launch positions, `:331` output exhaustion. Every case has a distinct subsequent prompt command, no jobs and exact frame counters. |
| `build/pipeline-evidence/1792459649186100000/validation/` | Passed the same 106 steps; baseline `117179/1280/115899`. `serial.log:5436` starts slow-transfer output; `:6901`/`:8026` are blocked-peer observations, `:8612` two canceled waits, `:8929`/`:9249`/`:9574` partial launch failures. The actual vector-6/CPL-3 fault and final statuses are required. |
| `outputs.json` and `decoded-files.json` in each pipeline directory | The independent GFS2 decoder retains actual bytes, lengths and hashes after host stop: OUT and APP are exactly 512 bytes, EARLY is `abc`, FULL is the acknowledged 512-byte alphabet prefix after output exhaustion. APP starts at 512 bytes before a 256-byte truncate/replace and 256-byte append, so an omitted truncate cannot pass. Input bytes remain unchanged and missing input creates no output. |
| `build/validation-evidence/1792458950209862000/serial-memory/` | Passed; `serial.log:1297` requires allocation rollback and `:1309` requires positive atomic startup, exact queued bytes and cleanup from the rebuilt donor. Serial SHA-256 `81be06c209761d0d55be3c0a979e40cbf4b4f309e9e7a17dd55ebbfa5290ced2`. |

Normal pipeline serial SHA-256:
`7338626c3e6b283d1a263e69928644c34efc363aaed80ac13ca8e8b18456b62e`.
Validation pipeline serial SHA-256:
`87c1a51ccfc6a5023a531d12f0de3bbe985a304ba4a9dde5205250c32c6b0f49`.
Their manifests record image, tool, source, command and artifact hashes.

`build/c3-pipeline-closeout/full-test-6af5440.log` retains the complete command
output, SHA-256 `0e5be2ebd896d3ccff35ead4d307da5b7fb5f699e2a7783f7949bdd4939506dd`.
`build/c3-pipeline-closeout/evidence-index.json` indexes 98 passed manifests
(including the separate focused memory gate) and verifies 435 retained artifact
hashes. Its SHA-256 is
`49c9a102a055af0a2b527a21584b9092007a776bfb0d916180a9e7ef3035a9b8`.

Strict Clippy passed for the changed kernel library/tests, memory-validation
kernel binary, ABI/shell libraries, validation shell binary and xtask/tests.
Formatting, Markdown links and kernel dependency directions passed. The scoped
unsafe review is `build/c3-pipeline-closeout/unsafe-changed-source.json`, SHA-256
`8ed73f99fd91d470a7b59bb2618363a4cef4c450de5113d916454eec15392b39`. It records syscall borrowing, private startup
arguments, deliberate Ring 3 faulting and mapped-data copy-outs. It is a scoped
source/lexical review; the pre-existing repository-wide unsafe inventory drift
was not relabeled as a completed audit.

The normal shell is 22,752 RX / 3,064 RW bytes; validation is 32,744 RX / 4,072 RW
bytes, within the unchanged 32,768/4,096 limits. PIPE.APP is independently built
at 2,032 RX / 16 RW bytes, within its original one-page limits. Its ELF SHA-256
is `3fa9533739eb2b9217293a84a05535828bf2bc6b53a7169667412eb1b9f86270`.
Rebuildable compiler output, generated SDK workspaces, initrd and disposable VM
images were removed after verification. Retained logs, manifests, fixture patches
and decoded bytes remain; `build/genos-data.img` is preserved. Cleanup removed
1.7 GiB of Cargo output plus 77,225,984 allocated bytes of generated artifacts.

Development failures remain separate from this passing evidence. On `a414ad8`,
the original one-event-per-tick live dispatch exhausted the unchanged 90-second
pipeline deadline after positive cases. The bounded ready burst fixed that
bottleneck. The first full run on `6a909e3` reached guest readiness at 28,172 ms
but lacked the required positive memory-startup marker after allocation rollback.
Commit `6af5440` fixes that probe feature guard and adds permanent omission,
order, forgery and duplication regressions. Both failed manifests and their
artifacts remain indexed as development failures; neither was relabeled passed.

The assigned pipeline criteria were closed on that historical branch source.
Merged-source verification remains separate. The full C1 spawn record and C3 job-control,
background ownership, terminal restoration and scripting criteria retain their
own roadmap statuses. The three-native-stage and 1 MiB persistent file limits above
remain explicit supported bounds.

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

## Cooperative component interface

The retained kernel components remain independent of the native controller.
`kernel/src/pipeline.rs` owns a `StreamPool<3, 32>`, at most four cooperative
stages and private two-entry stage registries. Their logical identities are not
process incarnations or Ring 3 grants. It allocates connecting pipes before any
start hook; each step polls every unfinished stage once and the caller must
yield. Stage exit closes both ends and calls stop once. Downstream drains to
EOF; upstream sees broken peer. All stages finish before last-stage status;
cancel/kill returns 130/137, preserves an already finished result and stops
unfinished stages without another poll. Failed setup stops attempted starts,
including the failing one, and never stops an unattempted stage. Drop cleans up.
`terminate_stage` performs the same close/stop for a logical stage; invalid or
repeated notifications cannot change the result. It is not an authenticated
process-death API. Existing job-controller tests consume this component.

`pipeline_redirect.rs` retains bounded partial-I/O source/sink adapters over
`RedirectIo`. Pending bytes retry, output selects truncate/append and stop clears
scratch/attempted backend resources. Zero nonempty writes, oversized counts and
I/O errors terminate the adapter. Its host backend remains in-memory; the
application workflow uses the real VFS/native controller above. Host deadlines
for these components are not scheduler or prompt-return proofs.

## Historical component execution record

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

At that component-only commit, native/VFS/scheduler/shell integration remained
open. The close-out above supplies the bounded three-child application workflow.
Those historical component modules changed no public ABI or disk format; the
later optional call 64 is documented above.
