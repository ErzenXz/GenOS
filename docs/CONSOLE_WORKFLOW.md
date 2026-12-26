# Console workflow and concurrent application acceptance (C5)

This document decomposes only the C5 end-to-end workflow and eight-application
workload bullets. The other C5 release, soak, performance and independent
reproduction criteria remain separate and open.

`cargo xtask test-console-workflow` builds an unpatched normal release image and
drives its actual Ring 3 serial shell on the 512 MiB, one-CPU
`genos-q35-tcg-v4` reference, without a NIC. The same gate runs at the end of
`cargo xtask test`. Both require clean committed source. Each supervised VM has
its unchanged 120-second deadline, 1 MiB serial limit and settling interval.
This local offline profile uses ASCII commands, GFS2 v3 on legacy ATA with
successful flushes honored by QEMU/trusted host storage, and trusted console
supervisor authority. Physical power loss, hostile input/security qualification,
TLS, multiuser identity, additional CPUs and physical devices are excluded.

## Acceptance checklist and evidence map

The executable checklist is `tools/test_console_workflow.py::WorkflowProof`.
Every row passed on the clean implementation commit named below. Evidence keys:

- **W:** [full workflow UART transcript](evidence/c5-workflow/full-workflow/write/serial.txt).
- **M:** [full workflow manifest](evidence/c5-workflow/full-workflow/manifest.json), including both VM phases and the independent snapshot decoder.
- **QMP:** [guest events](evidence/c5-workflow/full-workflow/write/qmp.txt) and [host commands](evidence/c5-workflow/full-workflow/write/qmp-commands.txt).
- **Q:** [native validation UART](evidence/c5-workflow/full-quota-validation/serial.txt), markers `USER_PROCESS_QUOTA_OK` and `USER_ROLLBACK_FULL_TABLE_OK`, with [clean-source manifest](evidence/c5-workflow/full-quota-validation/manifest.txt).
- **H:** [process-handle host tests](evidence/c5-workflow/process-handles.txt) and [source/result](evidence/c5-workflow/process-handles-result.json).
- **T:** [complete test output](evidence/c5-workflow/full-test.txt) and [source/exit result](evidence/c5-workflow/full-test-result.json).

| Criterion | Required proof and implementation | Retained local proof |
| --- | --- | --- |
| [x] Boot and edit/cancel commands | Exact normal boot/banner/input-ready sequence; cursor/delete editing; Ctrl-C of an unsubmitted write and absent-file readback. | W: normal startup, edit/cancel and absent-file readback. |
| [x] Create a project and edit/save/reopen files | `/USER/PROJECT/NOTE`; write, replace line, append line, reject invalid edit without mutation; exact text and hexadecimal bytes. | W: project commands and exact NOTE bytes; M: independent file decode. |
| [x] Native launch and pipe data | Real `pipe` native image via two-stage `cat < NOTE \| cat > COPY`; both stages zero; copied project bytes reopened. `hex` exits zero and is reaped. | W: pipe stage statuses 0,0, COPY readback and hex/reap. |
| [x] Cancel stuck work and recover shell | Real three-stage `gen \| cat \| hold`, parked marker, Ctrl-C, canceled statuses/130, no jobs and exact frame baseline. Explicit kill/reap and stale reap denial. | W: parked pipeline cancellation, status 130, job cleanup and memory samples. |
| [x] Replace shell with a live child | Held child, nonzero shell exit, replacement banner, cwd reset, no jobs and exact frame baseline. | W: held child, session replacement and baseline recovery. |
| [x] Guest reboot and durable bytes | Ordered guest power cleanup/drain; exactly one QMP `RESET` with guest=true/reason=guest-reset; fresh boot restores newer generation and exact NOTE/COPY bytes, `hex` status zero. No host reset command. | W + QMP: ordered guest reset and reopen; M: generations 1,10 and full bytes. |
| [x] Eight simultaneous applications plus shell within 512 MiB | Eight distinct native init children, all identity-matched ready/sleeping/waiting in one `ps`, with the command-serving shell alive. Ninth job rejected; live reap rejected; kill/reap all eight and restore exact physical frame baseline. | W: eight distinct live task/PID pairs in one ps, ninth denial and exact cleanup; M: peak=8. |
| [x] Actual selectable quota and exhaustion/cleanup | Kernel child quota query, zero (deny launch), invalid 9, restore 8, shrink below eight occupied records rejected; process-handle host tests and native validation authority/zero/exhaustion probe. | W: quota 0/9/8/7 cases; Q: native authority/zero/full/shrink proof; H: host exhaustion/reuse/cleanup. |
| [x] Independent persistence and harness refusal/cleanup | Additional host stop/fresh boot preserves disk hash; independent checksummed snapshot decoder compares both complete files. Host regressions reject omission, duplication, reordering, wrong live identity/state, wrong reboot generation, frame leaks and forged bytes; remove temporary disks/QMP sockets on every exit and reap VMs. | M: independent NOTE/COPY and unchanged remount hash; T: 16 refusal/cleanup regressions. |

Pipelines use actual native processes; held init applications are real Ring 3
processes with their normal runtime/scheduler/authority and resource cleanup.
The concurrency proof establishes a workload floor of eight applications plus
shell, with held workloads; it is not a sustained busy-app or 72-hour soak result.
The manifest counts announced init/hex child identities separately from pipeline
stages, which have their own whole-pipeline status records.

## Actual quotas

The runtime-selectable **child-record quota** is a per-owner admission limit:
`quota` queries it and `quota N` selects 0 through 8. Zero refuses new children.
Occupied records include completed children until reap. Shrinking below that
count fails without changing the limit or killing children. The limit survives
ordinary reap/cleanup within its owner and a new shell starts at 8. This does not
resize backing arrays or persist configuration. Shell launch, native spawn and
pipeline spawn share the same kernel `ProcessHandles::allocate` enforcement.
Only the exact owner's typed lifecycle capability with USE rights authorizes
query/change. See [ADR 0026](adr/0026-console-process-quota.md).

Other quotas remain fixed configuration constants, explicitly published here.
Raising those ceilings requires rebuilding and requalification. ABI 19 optional
call 68 / feature 512 adds quota control without changing layouts; SystemInfo
reports the backing child capacity. Native spawn's individual construction budgets
remain the separate [C1 contract](NATIVE_SPAWN.md).

| Resource | Current value | Configuration source |
| --- | --- | --- |
| Managed asynchronous processes including shell | 9 | `kernel/src/userspace.rs`: `MAX_ASYNC_PROCESSES` |
| Child handles / shell jobs per process | 8 backing/default; selectable 0..8 | `crates/abi/src/lib.rs`: `USER_PROCESS_HANDLE_CAPACITY`; `kernel/src/process_handle.rs` |
| Unified registry entries per process | 32 | `kernel/src/userspace.rs`: `HANDLE_TABLE_CAPACITY` |
| File / socket / stream handles per process | 4 each | `crates/abi/src/lib.rs`: `USER_{FILE,SOCKET,STREAM}_HANDLE_CAPACITY` |
| Streams / bytes per stream | 8 / 32 | `crates/abi/src/lib.rs`: `USER_STREAM_{CAPACITY,BUFFER_CAPACITY}` |
| Heap pages per process | 32 (128 KiB) | `crates/abi/src/lib.rs`: `USER_HEAP_PAGE_CAPACITY` |
| Frames per owner, including page tables | 64 | `kernel/src/frame_grant.rs`: `USER_FRAME_LIMIT` |
| Global frame grants | 8192 | `kernel/src/frame_grant.rs`: `GRANT_CAPACITY` |
| VFS nodes / bytes per file / bytes per path | 32 / 1048576 / 64 | `kernel/src/vfs.rs` with reference-disk backing, using `MAX_NODES`, `LARGE_FILE_BYTES` and `MAX_PATH_BYTES` |

`quotas()` reads these constants and rejects drift. The registry accommodates all
fixed per-owner handle classes together; increasing concurrency does not grant
new file/socket/stream authority. The workload retains unchanged stream, mapped
image, heap and physical-frame ceilings. Process slot keys remain generation-bound.
The nine global slots are shared by all managed processes; other admitted work can consume slots in profiles beyond
this offline shell workload.

## Close-out execution record

**Implemented, local evidence:** clean commit
`852c7f153379d290e43a44c29202db572a5e7697` passed the complete
`cargo xtask test` on October 21, 2026, including this combined workflow as its
final gate. The tested implementation source precedes the documentation/evidence
close-out commit. [Full output](evidence/c5-workflow/full-test.txt),
[exit/source record](evidence/c5-workflow/full-test-result.json) and
[280 retained manifests](evidence/c5-workflow/full-suite-index.json) identify the
actual runs and hashes. The 280 records include parent/profile manifests; they
are not 280 independent acceptance campaigns. All have passed status.

The host was macOS ARM, Rust 1.97.0 and QEMU 11.1.2 using x86_64 TCG, one CPU,
512 MiB and the pinned `genos-q35-tcg-v4` firmware/profile hashes. The workflow
used an unpatched normal release image with no NIC. Its
[QEMU arguments](evidence/c5-workflow/full-workflow/write/qemu-command.json)
and manifest retain the exact environment and image hash. No KVM, physical
hardware, independent clean-environment reproduction or remote CI is claimed.

| Observation | Combined guest-reboot phase | Additional host-stop/fresh-VM phase |
| --- | --- | --- |
| Steps / elapsed | 151 / 82,267 ms | 17 / 4,897 ms |
| Concurrent applications plus shell | 8 plus shell | one native hex child after reopen |
| Recovered snapshot generation | 1 then 10 | 10 |
| Announced native init/hex identities | 11, with pipeline stages recorded separately | 1 |
| Physical frames total/live/free | cold 117471/1280/116191; after guest reset 117472/1280/116192 | 117471/1280/116191 |

Every sampled cleanup within a boot returns to its exact baseline. Firmware
exposes one additional usable frame after guest reset; each total is checked
against that boot's reported usable-memory map, while live allocations remain
1280 across reboot. The independent decoder recovered the complete 30-byte NOTE
and COPY at generation 10. The write/remount disk hashes both equal
`0d08f2dfc446a020be0fc6a924716fdb53ff6f10f782262260fc359caa48ab8c`.
QMP records exactly one guest-origin reset, and the host command log contains
only capability negotiation and continue. The separate VM is read-only at the
guest filesystem level and does not change the disk hash.

The full suite passed host tests, storage/network/SDK/memory validation, all 188
CPU mapping-access runs across four feature profiles, both normal console
transcripts, recovery/session fixtures, all ten scripting cases, both pipeline
modes, console mode, four power cases and the combined workflow. The workflow's
16 host regressions also passed. The earlier standalone workflow on clean
`388851ee0817abba519bde41161bef8b7ca5d3c6` passed 151/17 steps with an eight-child
peak; its [manifest](evidence/c5-workflow/targeted/manifest.json) is retained as
an additional observation, not substituted for the final full-suite source.

Earlier failures remain under [the evidence archive](evidence/c5-workflow/README.md):
serial protocol overhead at the unchanged 120-second deadline, boot-map ordering,
stale source-pinned guarantee proof, validation image overflow, privilege-stack
headroom, a progressing no-HTTP network deadline and the old three-job normal
transcript. Fixes retained the existing probes, limits and budgets. The final
network run measured 61008 of 65536 privilege-stack bytes touched, leaving 4528
against the unchanged 4096 minimum; see
[raw serial](evidence/c5-workflow/full-network/serial.txt). Validation shell RX/RW
segments are 32740/4074 bytes against unchanged 32768/4096 limits; the normal shell
uses 24580/3250. [ELF segment sizes/hashes](evidence/c5-workflow/shell-layout.json)
retain those measurements without keeping build binaries.

The final no-HTTP network case completed in 29,600 ms of its unchanged 30,000 ms
budget; its [manifest](evidence/c5-workflow/full-suite-manifests/validation-evidence/1792557217757842000/network-without-http/manifest.txt)
and an earlier deadline failure are retained. That narrow observed margin and
the workflow elapsed times are local gate observations, not qualified latency
or long-run stability claims. The other C5 prerequisite, sustained workload,
soak, performance and independent release/reproduction criteria remain open.

## Historical bounded-slice record

The prior implementation `582133ba6d6e6d867ef0d43cd243bfa805d1c594` recorded an
end-to-end host-stop workflow and full-suite pass on October 19, 2026. Its eight
`wc` launches were sequential and its held-job peak was three plus shell, so it
did not close these two criteria. Its original ignored `build/` artifacts are
not retained by this close-out and are not acceptance evidence here. The new
tracked archive above supplies the combined guest-reboot and simultaneous-eight
proof on the named current implementation source.

## Candidate soak commands (guest run pending)

Run each command from the same clean commit with a separate ignored directory.

```sh
cargo xtask qualify boots build/boots
cargo xtask qualify mixed24 build/mixed24
cargo xtask qualify mixed72 build/mixed72
```

Each campaign keeps its release image. The boots lane runs 1,000 sequential
fresh QEMU processes with disposable media, input challenges, a temporary
pipeline, eight concurrent children, excess admission denial, pause, bounded
wait, resume, stop, reap and exact allocator and grant checks. The existing
`test-repeat` transcript remains separate. Mixed runs repeat this batch on
one boot, copy a seeded 1 MiB file through the shell, deny a third copy at
the 2 MiB limit and remove the previous clone before recopying. After host
stop the independent decoder checks both full files and the exact generation.
The first complete batch warms the workload before timing. Each command has
a 120-second progress limit. Mixed runs allow 600 seconds beyond the timed
interval for startup and completion, 20,000 batches and 256 MiB serial.
Starts are paced at least 15 seconds apart on fast hosts. Only a complete
batch after the interval can end the run.
A fresh boot retains the 120-second total and 1 MiB serial limits.

Repeat the command to resume, or append `--audit` to check the index against
retained files without booting. Keep the printed SHA-256 separately to detect
replacement of the entire index. This checks consistency, without signatures
or independent review. A failed step blocks reuse. An interruption retains
the partial step and restarts that whole step, at most three times. Timed
intervals never add across boots. Keep the index and evidence together.

## Ordered acceptance

`cargo xtask qualify acceptance build/candidate` runs the reference checks,
complete `cargo xtask test` matrix, standalone diagnostics, storage faults
and schedules, startup, CPU and IRQ probes, both performance collectors,
both full lifecycle campaigns, 1,000 fresh boots, 24-hour fixture pressure,
24-hour and 72-hour console workloads and the two-build image comparison.
The fixed order is in `tools/qualification_run.py`. The reference is TCG.
The separate KVM-only XM checks and independent host review remain outside
this profile. The console collector uses the tracked proposed limits.
Run on a dedicated clean checkout with no concurrent builds or emulators.

`build/candidate/index.json` records the full plan, candidate, current
step, ordered artifact digests and elapsed seconds. Existing suite logs and
raw VM artifacts retain their ordinary paths. The index binds copies of
new suite manifests, the supervised command logs and the soak records.
An interrupted command resumes from its start. A failed command stops the
series. Append `--audit` to verify the same plan on the clean revision.
No guest result is claimed here.
