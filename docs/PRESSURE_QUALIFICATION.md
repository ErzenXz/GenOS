# F6.6 optional single-boot qualification

This lane is separate from `cargo xtask test`. Run from clean committed source:

```sh
cargo xtask qualify lifecycle
cargo xtask qualify pressure --seconds 1800
# Full single-boot pressure run, on an uninterrupted host:
cargo xtask qualify pressure --seconds 86400
```

`lifecycle` runs the existing [10,000-cycle harness](LIFECYCLE_QUALIFICATION.md)
with its unchanged 600-second build and 1800-second execution deadlines. It
requires actual Ring 3 output, exit/kill/reap, PID reuse and exact per-cycle frame
recovery. It does not silently convert a shorter run into qualification.

`pressure` builds an immutable source archive in a disposable system temporary
directory with `validation-boot,memory-test-faults`. Its additive fixture runs
instead of continuing to the console after the existing generation probe. The
source archive, image and exact fixture hashes are recorded. It runs one Q35/TCG,
512 MiB, single-CPU VM, no NIC, with a fresh disposable ATA GFS2 data image. Actual
Rust/QEMU/firmware identity and mismatches against the frozen reference are
recorded; a portability pass does not establish frozen-reference qualification.

Each batch repeats production memory owner-quota exhaustion (64 frames, twice,
including an independent owner's allocation), then the existing real Ring 3
stream fixture (all eight streams, blocked read/write, peer exit/fault/kill,
cancellation, timeout, denied/stale authority and cleanup). It creates a full
1 MiB file in 512-byte chunks, denies an extra byte, commits it, discards the clean block cache
and reads and validates the selected record and external pages through ATA PIO, compares exact
bytes, then removes/commits/reads back its absence. This is guest-confirmed
readback under QEMU's device model, without physical power-loss claims.

Two initial commits warm both snapshot slots. Every batch must return exactly to
the baseline live/free frames, allocator total/regions, VFS node count and zero
active processes. Allocation/release deltas must agree exactly; allocator failure,
invalid-release and preparation-failure counters cannot change. The stream fixture
checks empty manager slots/registries/stream pool and frame cleanup internally.
The fixed block cache has eight valid clean entries at checkpoints; its cumulative
hit/miss/age/writeback diagnostics may grow. The allocator peak and cumulative
allocation/release/reclaimed counters are cumulative, not retained resources.
RAM VFS and snapshot buffers have fixed capacities; no dynamic cache allowance is
introduced. Each batch is followed by a wait until 1000 hardware ticks since its
start (nominally ten seconds). This is paced, repeated fixture pressure, not a
maximum-throughput benchmark or simultaneous whole-machine OOM workload.

The host starts the requested monotonic interval at `PRESSURE_READY`, after warmup.
It sends `Q` only after that interval. The guest finishes its current batch,
acknowledges a clean checkpoint and deliberately halts; QMP must still report
running with no reset/stop/shutdown. Startup is limited to 120 seconds, complete
record inactivity to 60 seconds and final cleanup to 60 seconds. Build has a
separate 600-second deadline. Serial records are limited to 4096 bytes and the
whole transcript to 128 MiB; exhaustion fails instead of truncating success.
Failure, interruption and timeout retain failed manifests and terminate/kill/wait
the child VM. Temporary archived source/build/image output is then removed.

Evidence is written to `build/pressure-evidence/RUN_ID/`: exact source/environment,
fixture, build output, serial/QEMU/QMP transcripts, actual timed interval,
resource results, deadlines, artifact hashes and data-image before/after hashes.
`qualifies_24h` is false for every short run; even a full-duration pass is scoped
to its recorded workload and environment. Retain reviewed evidence under
`docs/evidence/f6.6/` before deleting regenerable build output.

## Coverage gaps and status

The 24-hour criterion remains open until its complete evidence exists. This lane
does not establish release-image behavior, concurrent memory/IPC/disk saturation,
network/reset fault pressure, general application or terminal workflows, physical
hardware, host-power-loss durability, SMP, arbitrary interrupt schedules or C5's
72-hour console qualification. Intentional Ring 3 faults in the stream fixture
are expected; panic, fixture failure and continuation to the normal console fail.
Source/trace hashes are consistency checks, not independent reproduction or a
signed attestation. The [retained local evidence](evidence/f6.6/README.md) records the successful
10,000-cycle run, 1800-second smoke, source replay audits, 33 host tests, complete
passing committed-source suite and earlier failed attempts. No full 24-hour run
has been executed.

Rollback: remove the optional command and harness files. Production kernel source,
ABI and disk format are unchanged; all kernel additions exist only in disposable
fixtures. `build-memory-test` is the build-only validation entry used by this lane.

Replay the pressure evidence with exact source/fixture, duration, QMP and hash checks:

```sh
python3 tools/audit_pressure.py docs/evidence/f6.6/pressure-1800s
```

Current short pressure commands report incomplete qualification and exit
nonzero even after successful smoke cleanup. The audit distinguishes a
complete smoke transcript from a truncated or failed transport. Historical
evidence retains its original scope. The new large-file run is pending.
