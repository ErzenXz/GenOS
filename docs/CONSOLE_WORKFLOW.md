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
of eight applications plus shell concurrently. Interactive native pipelines and
foreground Ctrl-C workload cancellation are absent: the held workloads are
canceled using explicit `kill`/`wait`. Command-line Ctrl-C only cancels pending
input. Guest-initiated reboot, larger concurrent application capacity and the
remaining C5 prerequisites, sustained mixed workload, measurements and independent
reproduction remain open. Neither C5 checkbox is checked by this slice.

## Local evidence

Implementation verification is recorded here after the committed-source runs.
No remote CI or complete C5 qualification is claimed.
