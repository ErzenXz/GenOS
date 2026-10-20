# Bounded console workflow (C5 partial)

`cargo xtask test-console-workflow` builds an unpatched normal release image,
then drives the real serial shell on the 512 MiB `genos-q35-tcg-v4` reference.
The same gate runs at the end of `cargo xtask test`. Both require clean committed
source. Each boot has a 120-second deadline, a 1 MiB serial limit and a settling
interval. No existing test budget changes.

The first boot edits a command with cursor/delete keys, cancels an unsubmitted
write with Ctrl-C and checks that its file is absent. It creates `/USER/PROJECT`,
saves and edits `NOTE`, rejects an invalid line edit and reopens the saved text.
Eight separately launched native `wc` processes read that file sequentially;
each must report the exact byte/line/word counts and exit status zero before
reaping. Three held init jobs fill the child-job table, a fourth is denied, and
a live reap is denied. Kill/reap, stale reap denial, empty job listing and exact
physical frame-baseline recovery follow. A further held child is cleaned up
by nonzero shell exit and replacement; the replacement must accept commands,
reset cwd, have no jobs and recover the same physical frame baseline. Native
`hex` verifies every saved byte, including final LF, before and after remount.

The host terminates QEMU after acknowledged saves and launches a fresh VM using
the same disposable data image. This is **host stop and fresh boot**, as defined
in [CONTEXT.md](../CONTEXT.md), not guest shutdown/reboot. The second VM must
recover a newer snapshot, reopen the project and reproduce the exact hexadecimal
bytes and zero utility status. Its reads must leave the entire disk hash unchanged.
The storage assumption is successful ATA flushes honored by QEMU and trusted host
storage; this is not a physical power-loss experiment. The independent
[storage failure matrix](STORAGE.md) remains required.

`tools/test_console_workflow_harness.py` rejects every omitted, duplicated or
incorrectly ordered response in both phases (child identity and stdout may
interleave), foreign nonces, embedded boot markers,
wrong policy/snapshot, malformed hexadecimal output, reused child identities,
inconsistent/leaked frame samples, late faults and unexpected late evidence.
It also checks quota drift, disk cleanup on setup/either-boot failure, and VM
termination/kill/reap on early exit. Live evidence keeps raw serial bytes,
QEMU stderr/arguments, build output, source/image/environment identities, expected
file hex, phase counters, disk hashes and a manifest even on failure. VM disks
use a system temporary directory and are removed on success or exception.

## Actual quotas

These are compile-time configuration constants, not runtime-selectable quotas.
The harness records the current values and source names, and refuses drift until
the workload and documentation are reviewed. Raising limits requires rebuilding
and requalifying; this test neither raises them nor advertises configurable
per-spawn budgets.

| Resource | Current value | Configuration source |
| --- | --- | --- |
| Managed asynchronous processes including shell | 4 | `kernel/src/userspace.rs`: `MAX_ASYNC_PROCESSES` |
| Child handles / shell jobs per process | 3 | `crates/abi/src/lib.rs`: `USER_PROCESS_HANDLE_CAPACITY` |
| Unified registry entries per process | 20 | `kernel/src/userspace.rs`: `HANDLE_TABLE_CAPACITY` |
| File / socket / stream handles per process | 4 each | `crates/abi/src/lib.rs`: `USER_{FILE,SOCKET,STREAM}_HANDLE_CAPACITY` |
| Streams / bytes per stream | 8 / 32 | `crates/abi/src/lib.rs`: `USER_STREAM_{CAPACITY,BUFFER_CAPACITY}` |
| Heap pages per process | 32 (128 KiB) | `crates/abi/src/lib.rs`: `USER_HEAP_PAGE_CAPACITY` |
| Frames per owner, including page tables | 64 | `kernel/src/frame_grant.rs`: `USER_FRAME_LIMIT` |
| Global frame grants | 8192 | `kernel/src/frame_grant.rs`: `GRANT_CAPACITY` |
| VFS nodes / bytes per file / bytes per path | 32 / 512 / 64 | `kernel/src/vfs.rs`: `MAX_{NODES,FILE_BYTES,PATH_BYTES}` |

The concurrency peak here is three held applications plus the shell. Eight
sequential utility processes establish launch/reap reuse, **not** the C5 floor
of eight applications plus shell concurrently. This retained combined-workflow slice uses explicit `kill`/`wait` for held workloads
and Ctrl-C for pending input. Native pipelines and foreground pipeline Ctrl-C now
have separate [C3 evidence](JOBS.md#native-foreground-interruption); they have not
been qualified within this combined workload. Guest-initiated reboot within this combined workload, larger concurrent application capacity and the
remaining C5 prerequisites, sustained mixed workload, measurements and independent
reproduction remain open. Separate [C4 power acceptance](GUEST_POWER.md) now covers
ordered guest reboot and persistence. Neither C5 checkbox is checked by this slice.

## Local evidence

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
