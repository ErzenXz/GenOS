# Bounded byte streams (C1)

**Implemented, local reference-VM evidence.** The complete merged-source
`cargo xtask test` passes on clean `7126668`, including the real Ring 3 stream
proofs. The [merged acceptance and criterion audit](VERIFICATION.md#october-19-acadae-merged-acceptance-and-roadmap-audit)
retains current artifacts and supersedes the historical full-suite blocker below.

The stream item covers bounded byte transport, partial I/O, readiness, EOF,
broken-peer errors, cancellation and close. Structured endpoint messages remain
separate; a byte stream never interprets its payload as a message or capability.
The implementation is experimental ABI 19, image layout 2, optional feature
`USER_FEATURE_STREAMS` (value 4). Call 51 must accept that feature before an
application uses calls 56–61. Older kernels reject the unsupported feature.
No existing ABI record, syscall number or storage format changes meaning.

## Acceptance checklist and retained evidence

Each row enumerates a criterion in the roadmap item or its previously documented
runtime integration remainder. The permanent tests below are the retained inputs;
the local execution record follows this table. Host tests alone do not establish
scheduler or Ring 3 behavior.

| Criterion | Evidence |
| --- | --- |
| [x] Bounded streams, admission, exhaustion and failed-construction rollback | `kernel/src/stream.rs`: `local_creation_is_atomic_bounded_and_reclaims_both_ends` and `local_admission_collisions_zero_budgets_and_identifier_exhaustion_roll_back`, `exhaustion_rolls_back_both_registries_and_never_wraps_identifiers`; host tests cover registry rollback; VM `stream_probe::pool_exhaustion` and the local syscall fixture check owner/global ceilings and recovery. |
| [x] Partial byte I/O, wrap, backpressure and exact bytes | Host `partial_io_wraparound_and_backpressure_preserve_exact_bytes`, `repeated_transfer_larger_than_buffer_and_cleanup_is_lossless`; Ring 3 fixture performs 32/7/25-byte partial transfers and full/empty `WouldBlock`. |
| [x] Level readiness and scheduler parking/wake | Host `waits_are_exact_one_shot_cancelable_and_recheck_readiness`; `stream_probe::lifecycle` parks actual Ring 3 callers and wakes them for bytes, space and terminal peer states. `userspace_stream::wake_stream_waiters` retires each pending request before making its process runnable. |
| [x] Drained EOF | Host `writer_death_drains_bytes_before_eof_and_wakes_empty_reader`; Ring 3 terminal EOF and real-manager empty-reader exit/fault/kill cases; buffered drain after writer death is the host proof. |
| [x] Broken-peer errors | Host `reader_death_wakes_full_writer_with_broken_peer_and_reclaims`; Ring 3 nonempty write returns the distinct broken-peer error, and parked full writers wake after peer exit/fault/kill. |
| [x] Cancellation, timeout and one-shot completion | Host exact-token cancel/replay tests; Ring 3 cancellation through a typed process capability and bounded timeout; runtime clears pending state before returning `Canceled`/`TimedOut`, with no user pointer retained. |
| [x] Handle close, close while parked and stale reuse | Host `close_while_blocked_retires_wait_and_reuse_never_revives_it`; VM local close while waiting and subsequent wake, plus stale-handle denial after later creation. The host test proves stream-slot/token reuse denial; stale internal tokens cannot retire a newer registration. Public cancellation deliberately targets the current wait. |
| [x] Versioned syscall/runtime exposure, persistent pool and running creation/grant policy | ABI layout and syscall shape/feature tests; runtime result decoding test; real Ring 3 calls 56–61 and 15; manager-owned pool and exclusive process-capability grant. |
| [x] Process-manager exit/fault/kill and supervised cleanup | `ManagedProcess::revoke_resources` closes owned ends before clearing the registry on both terminal and supervised-child paths; VM cases check exact allocated-frame/active-process baselines, empty pool and authoritative registries. |
| [x] User-copy failure atomicity | Host `copy_failure_preserves_wrapped_prefix_and_eof_until_successful_scrub`, `copy_authority_and_backpressure_are_checked_before_callback`; Ring 3 invalid/cross-hole copy-in/copy-out and create buffers leave queued bytes/authority intact. Stack and owned-heap output buffers have positive proofs. |
| [x] Keep structured message/handle transfer separate | `endpoint.rs` retains its message protocol; `stream.rs` carries bytes only. Explicit exclusive grant is a distinct syscall, never payload parsing. Move tests preserve bytes and revoke the donor; runtime grant/cancel deny stale/foreign/wrong-rights authority. |

The execution record below identifies the tested source/profile and the
historical full-suite dependency. The later merged acceptance record establishes
the full-suite pass; a checked proof row alone does not establish it.

## Application interface and budgets

A `ProcessManager` retains a fixed pool of eight unidirectional streams, each
with a 32-byte ring, one exclusive reader and one exclusive writer. Each process
may own four ends, also charged to its 20-entry unified registry. Each I/O request
is at most 128 bytes. No heap/frame allocation occurs when creating a stream.
Pool/owner/registry/identifier exhaustion returns `USER_ERROR_UNAVAILABLE`
without publishing partial authority. Failed admission may consume identifiers.

- Call 56, `stream_create(pair_address, 16)`, atomically installs both ends in
  the caller and copies `{ reader: u64, writer: u64 }`; success is zero. A failed
  complete-range output check/copy leaves no pair or handle. The runtime returns
  `Result<UserStreamPair, StreamError>`.
- Calls 57/58, `stream_read(handle, output, capacity)` and
  `stream_write(handle, input, length)`, return the prefix count. A nonempty read
  of an empty live stream or write to a full live stream returns `WouldBlock`.
  Empty I/O returns zero after validating authority and direction, with no
  pointer access. Output may be in writable data, stack or owned heap; input may
  be any admitted readable image/stack/heap range. The complete nonempty range
  must be valid. Reads consume/scrub only after copy-out succeeds; writes copy
  the entire input to owned kernel bytes before publishing any prefix.
- Call 59, `stream_wait(handle, timeout_ticks)`, returns level state: 0 Pending,
  1 Ready, 2 Eof, 3 BrokenPeer, 4 Closed. Zero ticks polls without parking.
  Positive waits admit at most 10,000 timer ticks. Bytes/free space win over a
  simultaneous deadline; otherwise timeout returns `USER_ERROR_TIMED_OUT`.
  Readiness consumes no bytes; applications retry I/O after waking.
- Call 60, `stream_cancel(process_handle)`, requires the caller's exact typed
  process capability and a live matching target incarnation. It returns zero
  after canceling that target's current stream wait, which returns
  `USER_ERROR_CANCELED`; no current stream wait returns `WouldBlock`.
  Wrong-kind/rights, forged, foreign and stale process handles fail. A process
  capability already permits killing its target; this call adds interruption of
  its stream wait without termination.
- Call 61, `stream_grant(process_handle, stream_handle)`, exclusively moves one
  end into that live target's registry. The target owner/registry must have room;
  active waits cannot move. The opaque value and queued bytes remain unchanged,
  while the donor immediately loses authority. The application communicates the
  value through its separate endpoint/startup convention; arbitrary numeric
  values alone confer no authority. There is no duplication or ambient PID grant.
- Existing call 15, `close_handle`, also closes stream ends. Repeated/stale close
  fails. Closing a writer preserves bytes until drained EOF; closing a reader
  clears queued bytes and causes nonempty writes to return
  `USER_ERROR_BROKEN_PEER`. EOF is zero only for a nonempty read; zero-size writes
  still return zero on an authorized end after reader death.

All reserved syscall arguments must be zero. Errors use existing argument,
unavailable, would-block and timeout codes, plus `u64::MAX - 6` for BrokenPeer
and `u64::MAX - 7` for Canceled. Runtime wrappers preserve these distinctions.

## Ownership, scheduler and cleanup

`kernel/src/stream.rs` is allocation-free pure logic over `HandleTable`.
`kernel/src/userspace_stream.rs` is the runtime adapter. The admitted BSP owns
and serializes the manager and pool; IRQ entry never touches them. Operations
run after the current-process entry borrow and user CR3 have retired.
Process incarnation/slot pairs have an injective 64-bit encoding; admission
rejects incarnation overflow before encoding can alias an old owner. The pool
persists across slot reuse; its tagged handle and wait sequences reject wrap.

A readiness wait stores only an exact handle/owner/request token and deadline,
never a user pointer. The manager checks all at most four process slots before
each dispatch. It registers before parking and rechecks current level state, so
changes between registration and a later dispatch cannot lose a wake. Completion
clears the pending record before making the process ready. Close while parked
produces one Closed result. Exit/fault/kill closes all owned ends and discards the
local pending record before registry clearing; surviving peers observe EOF or
BrokenPeer. Supervised child teardown uses the same pool-aware revocation hook.
A live peer deliberately retains its stream slot until both ends close.

## Verification and scope

Narrow commands:

```
cargo test --offline -p kernel --lib stream::tests
cargo test --offline -p kernel --lib syscall::tests
cargo test --offline -p genos_abi
cargo test --offline -p genos-user-runtime --lib stream_tests
cargo xtask test-memory
```

The validation-only `kernel/src/stream_probe.rs`/`.S` fixture uses the production
ELF loader, Ring 3 syscall entry, real process manager and allocator. Its aggregate
`USER_STREAMS_READY partial=true copy_atomic=true waits=true canceled=true peers=true exhausted=true reclaimed=true`
marker is required by both the full validation contract and memory gate, and is
forbidden in normal binaries. Omission/duplication/wrong-phase harness tests cover
required markers. Every phase compares exact frame/active counts and stream/handle
ownership after cleanup. These are bounded local reference-VM proofs, without
remote CI, physical-machine, sustained-pressure, concurrent-thread or performance
qualification claims.

The [native spawn coordinator](NATIVE_SPAWN.md) has its own explicit
startup/stdio integration and retained manager/Ring 3 evidence through call 63.
The [C3 pipeline adapter](PIPELINES.md) defines a separate atomic two-end
native startup interface through feature 32 and call 64; its workflow execution
record is maintained there. These historical branch runs do not by themselves
qualify the combined source. General job-control ownership remains separate C3
work. Neither changes this byte-stream contract's creation/grant mechanism.
Network socket streams remain separate and do not acquire TCP guarantees here.
Rollback selects the complete previous kernel/runtime/app bundle and restarts
processes; no live handle or stream state migrates, and no disk format changes.

## October 19 historical branch execution record and close-out blocker

The final executable source is clean commit
`825fe18f5c226368e0db6faa65c9aa7b6e08d78c`. Its reference-VM manifests match
`genos-q35-tcg-v4` (Rust 1.97.0, QEMU 11.1.2, the pinned firmware, one CPU and
512 MiB). The later evidence-only documentation commit changes no executable
source. This patch spans the core, ABI, coordinator and fixture because an
application-visible stream requires all four boundaries; the test fixtures
account for most new lines. No dependency or capacity budget changed.

| Command/proof on final executable source | Result | Retained local evidence |
| --- | --- | --- |
| Host portion of `cargo xtask test` | Passed: 24 ABI, 475 kernel, 35 shell and 67 harness tests | `build/c1-stream-full-test-825fe18.log` |
| Runtime stream result decoding | Passed: 1 test | `build/c1-stream-runtime-test.log` |
| `cargo xtask test-memory` | Passed, including strengthened copy-in regression, every stream phase, shell readiness and fresh serial challenge | `build/validation-evidence/1792412178743471000/serial-memory/`; command output `build/c1-stream-memory-final.log` |
| Full validation boot within `cargo xtask test` | Passed, including the stream aggregate, full observation window and fresh challenge | `build/validation-evidence/1792412311644494000/serial/` |
| Complete `cargo xtask test` | **Failed** at unchanged 30,000 ms serial-input deadline; later phases were not reached | `build/validation-evidence/1792412352294840000/serial-input/`; command output `build/c1-stream-full-test-825fe18.log` |
| Clean original-baseline `cargo xtask test-serial` control | **Failed** at the same unchanged 30,000 ms deadline on `22fcdc194864def7b4dcd57d16292b16de24b6ed` | `build/validation-evidence/1792411666280514000/serial-input/`; command output `build/c1-stream-baseline-serial-control.log` |

The final memory transcript SHA-256 is
`501d7cb5d61739178e056e8ba58c8ab9bd03446a85da1a83431691e7ccc27be2`.
It completed at 37,918 ms. The successful full validation boot completed at
40,180 ms; its serial SHA-256 is
`5bbc25411ecfff2e16d2bf00fcbba3e8b09087baea47ba838bbe1a51a136eaf5`.
Both manifests record clean source, matching environment and `status=passed`.

Earlier clean `971cda9` full attempts also missed the serial-input deadline,
or reached readiness at 52,032 ms of the 60,000 ms deep-serial budget, leaving
less than its mandatory 12,000 ms observation window. The stream aggregate
passed before these failures. Their failed manifests and command logs remain
in `build/validation-evidence/` and `build/c1-stream-full-test-*.log`; no failed
run was relabeled successful. The baseline control also times out without this
change. Together with the variable unchanged-source timings, this supports an
environmental deadline blocker; it does not measure stream overhead or establish
a controlled performance comparison. The earlier
[post-batch investigation](VERIFICATION.md#october-19-post-batch-serial-timeout-investigation)
records the same baseline gate's sensitivity to host load.

Strict Clippy passed for the changed ABI/runtime/build-tool targets and the
validation kernel, whose Rust source is unchanged by the final assembly-test
hardening. Formatting, documentation links, dependency direction and the lexical
unsafe inventory pass. The inventory records source context, including preexisting
baseline drift; it is not an independent semantic unsafe review. The stream core
and runtime adapter add no unsafe block; the new unsafe sites are bounded user
wrappers and validation fixture access to its owned inactive data/linked ELF.

`build/c1-stream-evidence-index.json` lists individual manifest and log hashes,
including the failed development fixture, committed successes, deadline failures
and baseline control. Its SHA-256 is
`94fac1f51d85693d5d2dd73fddfce44a2a1a8b45d3b3378702c8ad72213e8114`.
Rebuildable target directories, exported SDK workspaces and
VM disk images were removed under the disk-space instructions; required local
logs/manifests and committed fixture inputs remain. No build output is committed.

**Remaining dependency:** a reference-host execution that completes the complete
`cargo xtask test` under its existing budgets. Keep the roadmap item unchecked
until that committed-source result is retained; then update this execution record.
The scoped reviews found no remaining implementation gap in this stream item.
No remote, physical-hardware or long-duration result is claimed.
