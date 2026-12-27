# C5 and N1.5 performance evidence

The measurement lane uses an Apple M2 Pro ARM host and software-emulated x86_64.
**TCG timing is not representative of physical x86_64 or KVM.** No cross-OS
comparison, throughput improvement or hardware interrupt-latency bound is claimed.

## Close-out criteria and evidence map

Status follows [ROADMAP.md](../ROADMAP.md#status-language). The measured slice targets
the C5 measurement bullet and the named N1.5 baseline, not C5 qualification.
Complete IF-off span instrumentation remains local implementation work; the
callback maxima cannot close that part of C5.
The [retained evidence index](evidence/c5-performance/README.md) maps each run to its
source/profile and preserves rejected attempts. The [full regression result](evidence/c5-performance/full-result.json)
passes on clean `10d6069`; no complete C5 qualification is claimed.

| Criterion | Implementation and required retained evidence | Status |
| --- | --- | --- |
| Exact source, compiler, host CPU/OS, firmware, devices, image and commands; explicit cache policy | [Release manifest](evidence/c5-performance/release/manifest.json), [fault summary](evidence/c5-performance/network/summary.json) and per-boot command JSON | Implemented, local evidence |
| Cold and warm boot to actual input owner | Three fresh QEMU processes/disks and three native guest reboots; readiness plus current nonce roundtrip; [raw samples and spread](evidence/c5-performance/release/manifest.json) | Implemented, local evidence |
| Idle CPU, wakeups and memory | Two-second idle window; raw macOS process resource counters, hardware timer IRQ deltas, guest frame counts and host RSS; [raw samples and spread](evidence/c5-performance/release/manifest.json) | Implemented, local evidence |
| Input and command response | Single serial key echo plus a checked echo command; host monotonic timestamps; [raw samples and spread](evidence/c5-performance/release/manifest.json) | Implemented, local evidence |
| Syscall, process, stream and storage costs | 128 checked ping calls, 128 checked 32-byte stream roundtrips, native WC launch/execute/reap, two-stage 128-byte pipeline, save acknowledgement and reopen; exact bytes after reboot; [raw samples and spread](evidence/c5-performance/release/manifest.json) | Implemented, local evidence |
| Complete worst observed IRQ-masked span | Read-only callback counts/maxima cover only the scope below; raw CLI, already-masked and assembly spans still need instrumentation | Partial; local implementation remains |
| N1.5 throughput, latency, CPU, memory and queue baseline | Eight checked UDP and eight checked TCP exchanges; repeated existing concurrent TCP fault workload; host CPU, guest frame/static memory and receive-buffer/queue context; [release samples](evidence/c5-performance/release/manifest.json) and [fault samples/spread](evidence/c5-performance/network/summary.json) | Implemented, local baseline; full regression recorded in index |
| Samples, spread, failures, correctness and budgets | Raw serial/event/manifest files; all samples plus min/median/max/range; [correctness evidence](evidence/c5-performance/README.md) and [evidence-derived budget proposal](evidence/c5-performance/proposed-budgets.json) | Baseline evidence retained; candidate budget qualification remains open |

## Profiles and reproduction

```sh
python3 tools/perf_console.py --output /tmp/genos-console-perf --samples 3
python3 tools/perf_network.py --output /tmp/genos-network-perf --samples 3
```

Both commands reject dirty source, an existing destination, reference-environment
mismatch, changed source/image identity and incomplete evidence. Run them
sequentially without other GenOS builds or benchmarks. They build the exact source,
retain build output as text and use disposable media. The console collector owns
loopback TCP 18080/UDP 18081 echo fixtures; occupied ports fail instead of replacing
another service. It terminates/reaps QEMU and joins fixture threads on failures.
Raw logs and a failed manifest survive errors. The next attempt needs a fresh
output directory. No network tuning defaults or correctness budgets are changed.

`genos-q35-tcg-v4-perf-release-v1` derives from the
[reference profile](REFERENCE_VM.md): pinned q35/CPU/firmware, single-thread TCG,
one BSP, 512 MiB, modern VirtIO user networking and separate GFS2 IDE disk. The
kernel and bootloader use Cargo release; userspace uses the existing optimized
userspace profile. `cargo xtask build-perf` enables only `performance-metrics`,
which records the existing masked/IRQ callback timers and serves `/PERF.STATUS`
through immutable read-only capability snapshots. Normal release builds omit
these timers and this file. No validation boot probes run in this image. The
`perfping`/`perfstream`/`perfudp`/`perftcp` commands perform work only when explicitly invoked.

The separate network collector measures **validation/network-test-faults**, with
the development kernel and deliberate loss, reordering and congestion. Its
throughput and ACK ticks are not pooled with the measured-release wall samples.
Its exact commands, image hash, guest samples and each network serial log
remain alongside every sample, with one separate no-HTTP proof. The
`cargo xtask bench-network COUNT` lane builds the fault image once and repeats
fresh partitioned data disks against that same image. The ordinary
`test-network` path keeps its original single-run behavior. A bounded 90-second
host-port readiness wait occurs before a benchmark VM starts; guest deadlines
and all correctness budgets are unchanged. Whole-campaign host CPU includes
builds, the readiness wait, three fault boots and the separate no-HTTP boot. The legacy `cargo xtask bench` measures a
validation boot including teardown and polling; the old 3.886-second report has
no retained raw logs here and is not current acceptance evidence.

## Measurement boundaries

- Cold means a fresh emulator process, seeded disposable data volume and snapshot
  boot volume. Host caches are not evicted. Warm means an ordered guest reboot in
  the same QEMU process, preserving the data volume. It is not suspend/resume or
  proof that physical storage/firmware caches were flushed.
- Boot time begins before process creation (cold) or before writing `reboot`
  (warm). It ends after `NORMAL_SHELL_READY`, the prompt, and a unique echo
  roundtrip through the actual shell input capability. Teardown is excluded.
- Input is one serial `e` byte to its observed echo; the rest of the echo command
  proves the editor kept that byte. Command time is submit-to-response-and-prompt.
  This measures the serial path, not USB keyboard hardware.
- All wall durations include host scheduling, serial transport and measurement
  work. Batched syscall/stream samples include marker output and guest scheduling;
  they must not be divided into a claim about isolated trap/copy CPU latency.
  Each phase is a separate command timed from host submission to checked result
  and prompt; buffered marker-to-marker intervals are diagnostic only.
  Every ping result, stream byte, capacity denial, stale denial and reallocation
  is checked. The native-process sample includes help and explicit reap.
- GFS2 save cost includes the existing truncate plus write acknowledgements.
  Pipeline output and a fresh-open read are checked exactly; guest reboot must
  recover the same 128 bytes. This uses QEMU writeback IDE assumptions and is not
  a physical power-loss guarantee.
- Idle has no guest commands during the two-second host CPU interval. Raw Darwin
  `proc_pid_rusage(RUSAGE_INFO_V0)` user/system counters are Mach absolute units;
  `mach_timebase_info` converts them to seconds. RSS is resident bytes converted
  to KiB. Raw values and the numerator/denominator are retained. See Apple's
  [resource implementation](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/kern/bsd_kern.c).
  Package/interrupt wakeups are **host process** counters. Guest timer IRQ deltas
  bracket the two snapshots and include snapshot command overhead. The terminal
  currently busy polls; these IRQ counts are not HLT exits, nor evidence of a
  guest low-power state. Guest allocated frames and host RSS are separate metrics;
  neither the image size nor 512 MiB configured RAM is called resident memory.
- Masked samples cover outer enabled-to-masked Rust callbacks from post-CLI
  timestamp to callback retirement. Recorder/STI tails, explicit raw CLI spans,
  assembly entry/XSTATE/IRET and intervals already masked on entry are excluded.
  IRQ samples cover returning Rust callbacks/EOI, excluding assembly tails.
  The cumulative maximum is the worst **observed sampled interval**, not a
  complete IF-off upper bound. TSC units stay raw and are never converted to
  physical cycles or nanoseconds. Profiling overhead is present.
- Release network is eight sequential 128-byte request/reply exchanges per
  protocol against host loopback services. TCP includes connection/FIN per
  request; these are the compatibility synchronous bounded-poll syscalls, not
  asynchronous-stream saturation. Payload throughput counts returned application
  bytes only. Batch wall latency includes setup/polling/serial command submission and completion.
  Host QEMU CPU covers the `perfudp` and `perftcp` command batches, with raw before/after
  counters; it is not guest network-only CPU attribution.
- NetworkStack bytes and reserved VirtIO DMA bytes are bounded static allocation
  footprints, not all network memory or peak RSS. The DMA reservation includes
  permanent RX/TX queue and RX buffer storage including owner-wrapper alignment, plus the one-page TX grant. Live
  guest frames are checked before and after all work. Quiescent stream/SYN slot
  occupancy must return to zero. The fault workload also publishes observed
  receive-buffer high-water, configured descriptor capacity, congestion/window,
  notifications, IRQ completions and recovery work. Observed admitted completed RX batch and outstanding TX descriptor maxima are
  recorded after validation/publication. RX device-owned posted buffers are
  fixed at eight; TX admits one outstanding descriptor despite its eight-entry
  ring. These samples are not continuous device-internal occupancy. Dynamic
  allocation attribution and bulk sustained bandwidth are not measured.
  More demanding workloads require new baselines before tuning for them.

## Correctness and failure coverage

`cargo test -p genos-shell perf` covers fixed work, each injected syscall failure,
corrupt payloads, empty/full stream denials, both-close attempts, stale endpoints
and reuse. `cargo test -p kernel --lib memory_report` checks bounded snapshot
formatting including overflow refusal. The Python collector tests cover malformed,
missing, duplicated, out-of-phase, stale and hash-corrupt evidence; serial budget
and deadline exhaustion; teardown on exceptions; resource unit conversion; and
loopback service cleanup. `cargo xtask test` includes these host collector tests.
The existing independent `test-network` correctness budgets remain unchanged.

## Remaining scope

No physical hardware/KVM performance, independent-host reproduction, long idle or
mixed-load soak is claimed. Those belong to separate roadmap qualification rows.
Candidate regression budgets and retained local campaign results are recorded
below after measurement; they do not establish a production performance target.

## Source review for the measurement adapter

The only added Rust unsafe site borrows `DATA.file_buffer` for the synchronous
`perfnet` command. Its editor reference addresses a disjoint field and command
bytes have already been copied to the stack. No nested command/file operation
runs while this buffer is borrowed. Compatibility network copy-out checks the
mapped ABI data page and bounded length; the adapter copies exactly 128 bytes
back only on a complete response. Errors never read stale response bytes.
The ordinary trap wrappers, DMA owner and interrupt exclusion contracts remain
unchanged. The measured feature merely admits the existing owner-serialized
callback counters in a separately named release build; zero budgets remain
observational. Snapshot collection acquires/retire scopes sequentially, and
never returns subsystem references. Inventory/source hashes and shifted review
locations were refreshed after inspecting these callers, without changing the
older per-site review conclusions. No source-review claim is independent review.

The queue counters record admitted RX completed-batch size only after the full
descriptor check, and published TX depth only after notification. Existing
coalesced-completion, invalid-admission and timeout tests now assert the observed
maxima; no descriptor, address, DMA lifetime or queue budget changed.

## Retained local results

Release source `1c69ae0a627430add3b39e151eea1eab9ff5569f` ran on Apple M2 Pro
Mac14,9 with 16 GiB host RAM, macOS 27.0.1, Rust 1.97.0, QEMU 11.1.2 and the
pinned firmware. The complete identity and image digest are in the release
manifest. Three cold launches and three guest reboots passed every probe.
Guest sources are unchanged in fault-campaign source
`d8b173d467cb05b7e06afefc7a485056d5558185`; its tooling and image identity are
recorded separately. Host load and thermal state were not controlled.

| Measured quantity, three samples | Min | Median | Max | Range |
| --- | ---: | ---: | ---: | ---: |
| Cold boot + input (ms) | 2115.842 | 2132.406 | 2146.006 | 30.164 |
| Warm guest reboot + input (ms) | 2667.528 | 2672.758 | 2684.079 | 16.551 |
| Idle QEMU CPU (%) | 99.930 | 100.039 | 100.147 | 0.217 |
| Idle QEMU RSS (KiB) | 143056.000 | 143520.000 | 144000.000 | 944.000 |
| Single serial key echo (ms) | 0.051 | 0.082 | 0.096 | 0.044 |
| Echo command (ms) | 358.056 | 358.288 | 359.685 | 1.629 |
| 128 ping command (ms) | 100.611 | 102.047 | 102.799 | 2.187 |
| 128 stream roundtrips command (ms) | 790.484 | 792.480 | 798.311 | 7.827 |
| Native WC launch/execute/reap (ms) | 315.517 | 316.530 | 316.557 | 1.040 |
| 128-byte pipeline (ms) | 583.942 | 584.092 | 584.152 | 0.210 |
| Storage write acknowledgement (ms) | 425.738 | 426.082 | 436.255 | 10.517 |
| Storage reopen/read (ms) | 147.153 | 153.962 | 154.720 | 7.567 |
| Eight UDP exchanges command (ms) | 222.257 | 222.678 | 226.815 | 4.558 |
| UDP returned payload (B/s) | 4514.684 | 4598.570 | 4607.272 | 92.588 |
| Eight TCP exchanges command (ms) | 439.813 | 445.559 | 460.399 | 20.587 |
| TCP returned payload (B/s) | 2224.156 | 2298.236 | 2328.263 | 104.107 |
| Both network commands QEMU CPU (s) | 0.670 | 0.671 | 0.684 | 0.015 |
| Sampled masked callback maximum (raw TSC) | 3115000.000 | 3164000.000 | 3181000.000 | 66000.000 |

Every release sample had exactly 1280 allocated guest frames before and after
all work, zero active stream/SYN slots after cleanup, a 6304-byte NetworkStack
and 32768-byte static DMA/TX reservation. RX admitted completed-batch maximum was
three; TX published depth maximum was one. Guest timer IRQ deltas were 221 over
the snapshot-bracketed idle interval; raw host interrupt-wakeup deltas were
401–403 during the two-second CPU interval, with zero package-idle wakeups.
Warm reboots retained one more usable/allocated kernel frame and one additional
firmware memory-map region pair; free frames stayed 115980. This is a separate
boot map, not within-boot allocator growth. Kernel/firmware reservations outside
the managed allocator are not counted as allocated guest frames.

The accepted fault campaign uses one image SHA256
`d9a8f02279c645cfce6ab24fa4f251832d98c06c71366f5b95a58b90eccba6a2` and identical
initial data-disk hashes in all three boots. All three and the separate no-HTTP
boot passed. Raw results are in the fault summary:

| Fault workload, three samples | Min | Median | Max | Range |
| --- | ---: | ---: | ---: | ---: |
| Guest elapsed ticks | 82 | 90 | 94 | 12 |
| Returned payload milli-bytes/tick | 11436 | 11944 | 13109 | 1673 |
| Largest ACK observation (ticks) | 1 | 1 | 1 | 0 |
| Receive-buffer high-water (bytes) | 256 | 256 | 256 | 0 |
| Recovery polls | 419 | 423 | 471 | 52 |

Every fault sample observed 1075 payload bytes, three retransmissions/congestion
events, one reorder, RX completed-batch maximum two and TX published depth one.
The memory snapshot occurs at budget acceptance with one active stream; it is
not the later cleanup sample. Whole-campaign host CPU was 237.859 s user
plus 7.143 s system over 137.317 s wall. Builds can run on multiple host
cores, so this sum is not one-vCPU network time or a per-boot sample.

Earlier attempts remain under the evidence index: unreliable buffered-marker
timing, missing diagnostics, a host-port bind failure, changing rebuilt images
and a missing wake witness. The latter's third boot reached all network budgets
but not USER_SOCKET_WAIT_WAKE; the unchanged retry passed. Its cause remains
unresolved. No existing timeout, marker, stack/queue capacity or regression
budget was weakened or omitted to admit the retry.

The frozen budget file proposes loose investigation triggers from these samples;
it is not a retroactive pass criterion. Complete IF-disabled span instrumentation
and a later candidate run evaluated against predeclared acceptance budgets remain
local work before closing the full C5 measurement bullet. Hardware timing,
independent reproduction and long-run console qualification remain separate rows.

## Measured release v2

Three samples pass on clean `58b604d6`; see the
[retained run](evidence/december-27-reference-boots/README.md).

The collector now brackets the existing same-boot ping, stream, persistent
write/read, WC/reap, pipeline and UDP/TCP commands with [BSP interval
snapshots](IRQ_GUARDS.md#measured-bsp-transition-brackets-guest-run-pending).
Workloads are sequential. Each category must advance, including retirement.
Counts are deltas. Maxima include earlier activity since IRQ enable, so a
failed bound cannot be attributed to one command. Raw snapshots and spread
are retained separately from the v1 callback measurements.

Run `python3 tools/perf_console.py --output build/span-observe --samples 3`
first. For a subsequent clean run with a predeclared positive raw TSC limit,
use a fresh output directory and add `--span-limit-tsc LIMIT`. The host
rejects any enclosing maximum above that value. A limit of 1 is a negative
control and must fail with a span budget error. An omitted limit records
observations only. No candidate limit is inferred from the older callbacks.

The v2 idle snapshots also report completed terminal iterations without a
dispatch, transitions from polling to dispatch, and raw TSC accumulated in
polling and all iterations. The ratio includes interrupt handling during
each timed loop body and excludes the trailing spin hint and recorder.
It measures the terminal's polling share, not physical CPU sleep. Guest
deltas include snapshot command work. The separate two-second host CPU
and wakeup measurements retain their existing boundaries.

## Candidate limits and Linux collection (v2 limits pending)

**The command below cannot pass yet.** The collector reports profile v2, and the
only budget file is frozen for v1, so evaluation stops with "wrong or empty
performance budget". Declare v2 limits in a new file before a qualifying run.

`python3 tools/perf_console.py --output build/perf-candidate --samples 3 --budgets docs/evidence/c5-performance/proposed-budgets.json`
records the supplied limits and their digest before launch. Every sample must
meet the floors and ceilings, including the sampled masked callback maximum.
This evaluates the existing proposal as an investigation gate. Candidate
approval and complete IF-off instrumentation remain open. Stream and pipeline
payload rates use checked bytes divided by whole command wall time.

On Linux the collector records QEMU user/system ticks and resident pages
from procfs with clock and page units. Host package and interrupt wakeup
fields remain Darwin-only. Both platforms retain guest timer IRQ deltas.

## Clean release comparison

`cargo xtask qualify reproduce build/compare` compiles the freestanding
kernel and UEFI loader twice in separate archived source and target trees.
`cargo xtask qualify reproduce build/compare-image --image` additionally
compares both userspace binaries, the initrd and raw FAT boot image using
the normal image builder. The latter requires mtools. Any byte difference,
including volume identity or timestamps, fails the comparison. The report
lists both sets of SHA-256 hashes and mismatches. Both builds share one
host and dependency cache. Independent reproduction remains separate.

The comparison and console soak builder set UTC, `SOURCE_DATE_EPOCH=946684800`
and UEFI linker arguments `/timestamp:0 /debug:none`. On the starting
revision two unmodified UEFI builds differed in their timestamp and CodeView
records. The isolated qualification profile removes these variable records
at link time. Normal xtask builds retain their existing flags. The comparison
hashes the resulting files without post-processing. FAT tool behavior is
still subject to the raw comparison.
