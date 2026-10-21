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
The retained run below must pass every row before either roadmap checkbox closes.

| Criterion | Required proof and implementation |
| --- | --- |
| [ ] Boot and edit/cancel commands | Exact normal boot/banner/input-ready sequence; cursor/delete editing; Ctrl-C of an unsubmitted write and absent-file readback. |
| [ ] Create a project and edit/save/reopen files | `/USER/PROJECT/NOTE`; write, replace line, append line, reject invalid edit without mutation; exact text and hexadecimal bytes. |
| [ ] Native launch and pipe data | Real `pipe` native image via two-stage `cat < NOTE \| cat > COPY`; both stages zero; copied project bytes reopened. `hex` exits zero and is reaped. |
| [ ] Cancel stuck work and recover shell | Real three-stage `gen \| cat \| hold`, parked marker, Ctrl-C, canceled statuses/130, no jobs and exact frame baseline. Explicit kill/reap and stale reap denial. |
| [ ] Replace shell with a live child | Held child, nonzero shell exit, replacement banner, cwd reset, no jobs and exact frame baseline. |
| [ ] Guest reboot and durable bytes | Ordered guest power cleanup/drain; exactly one QMP `RESET` with guest=true/reason=guest-reset; fresh boot restores newer generation and exact NOTE/COPY bytes, `hex` status zero. No host reset command. |
| [ ] Eight simultaneous applications plus shell within 512 MiB | Eight distinct native init children, all identity-matched ready/sleeping/waiting in one `ps`, with the command-serving shell alive. Ninth job rejected; live reap rejected; kill/reap all eight and restore exact physical frame baseline. |
| [ ] Actual selectable quota and exhaustion/cleanup | Kernel child quota query, zero (deny launch), invalid 9, restore 8, shrink below eight occupied records rejected; process-handle host tests and native validation authority/zero/exhaustion probe. |
| [ ] Independent persistence and harness refusal/cleanup | Additional host stop/fresh boot preserves disk hash; independent checksummed snapshot decoder compares both complete files. Host regressions reject omission, duplication, reordering, wrong live identity/state, wrong reboot generation, frame leaks and forged bytes; remove temporary disks/QMP sockets on every exit and reap VMs. |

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
| VFS nodes / bytes per file / bytes per path | 32 / 512 / 64 | `kernel/src/vfs.rs`: `MAX_{NODES,FILE_BYTES,PATH_BYTES}` |

`quotas()` reads these constants and rejects drift. The registry accommodates all
fixed per-owner handle classes together; increasing concurrency does not grant
new file/socket/stream authority. The workload retains unchanged stream, mapped
image, heap and physical-frame ceilings. Process slot keys remain generation-bound.

## Close-out execution record

Pending clean-source VM and full-suite qualification. Checkboxes above remain
open until retained passing evidence is committed. The earlier slice below does
not qualify the new runtime quota/concurrency contract.

## Historical bounded-slice evidence

Clean implementation commit `582133ba6d6e6d867ef0d43cd243bfa805d1c594`
passed `cargo xtask test-console-workflow` and the complete `cargo xtask test`
on October 19, 2026. The environment matched Rust 1.97.0, QEMU 11.1.2,
pinned firmware and the 512 MiB, one-CPU TCG reference with no NIC. No remote
CI or complete C5 qualification is claimed. This final evidence update changes
documentation only; the named implementation commit is the tested source.

| Run | First boot | Fresh boot | Retained evidence directory |
| --- | --- | --- | --- |
| Standalone gate | 121 steps, 74,139 ms | 15 steps, 9,043 ms | `build/console-workflow-evidence/1792439092988792000/` |
| Gate within full suite | 121 steps, 74,076 ms | 15 steps, 8,965 ms | `build/console-workflow-evidence/1792440309499094000/` |

Both runs recovered snapshot generation 7 and exact 30-byte file contents. Each
recorded 13 distinct native/init child identities across the first boot's shell
sessions and one further native identity after fresh boot. The eight `wc`
launches were sequential; the held-job concurrency peak was three plus shell.
All sampled cleanup/replacement/fresh-boot baselines were total=117499,
live=1277, free=116222 physical frames. The full-suite write/remount disk hashes
were identically `aabb35b170843b622c79e61f9120f4c3107ada6d1574cbd560951b2e709e30f5`.
Elapsed values are these gate observations, not qualified performance budgets.

The full suite also passed 507 kernel library tests, 40 shell library tests,
75 xtask tests, all ABI suites, the normal storage/network/SDK/memory matrix,
52 exact-address CPU protection runs across four feature profiles, normal
debug/release transcripts, recovery/session fixtures and all ten normal/validation
scripting cases. The new ten-test harness suite passed in both gate invocations.
Formatting, strict xtask Clippy, documentation links and the frozen roadmap audit
passed separately; the original checklist remains 58/100 with 0/13 console
qualification criteria checked.

Retained aggregate output is
`build/console-workflow-evidence/full-test-582133b.log`
(SHA-256 `bca17019cd4ca628c53c5b2321edf78d98811572681137d7e0dcdd554869adbc`).
`build/console-workflow-evidence/evidence-index-582133b.json` indexes 96 manifests
on this implementation source with paths and SHA-256 values; this includes the
standalone gate and fixture/profile runs, not 96 independent acceptance gates.
Its SHA-256 is `ab60afe397c53142181f32e256c2e2739196f45c10d288e551957f2302e44b3d`.
The full-suite workflow manifest SHA-256 is
`42d21191b62547da8b515b289091896a025547bc15c7ca50d0a820facb753407`.

An initial committed harness (`6d7a32b`) rejected native hex output arriving
before its job announcement. That failed run remains under
`build/console-workflow-evidence/1792438958539763000/`. The follow-up accepts
identity/output interleaving while requiring both, unique identity, ordered
payload and successful reap. Its permanent regression enumerates valid identity
positions among native output lines while omission/duplicate tests still fail.
No existing test or budget was weakened.
