# C5 and N1.5 performance evidence

The measurement lane uses an Apple M2 Pro ARM host and software-emulated x86_64.
**TCG timing is not representative of physical x86_64 or KVM.** No cross-OS
comparison, throughput improvement or hardware interrupt-latency bound is claimed.

## Close-out criteria and evidence map

Status follows [ROADMAP.md](../ROADMAP.md#status-language). The measured slice targets
the C5 measurement bullet and the named N1.5 baseline, not C5 qualification.
Complete IF-off span instrumentation remains local implementation work; the
callback maxima cannot close that part of C5.
The retained run directories are populated only after a clean committed campaign.

| Criterion | Implementation and required retained evidence | Status |
| --- | --- | --- |
| Exact source, compiler, host CPU/OS, firmware, devices, image and commands; explicit cache policy | `tools/perf_console.py`, `tools/perf_network.py`; campaign manifests and per-boot command JSON | Pending campaign |
| Cold and warm boot to actual input owner | Three fresh QEMU processes/disks and three native guest reboots; readiness plus current nonce roundtrip | Pending campaign |
| Idle CPU, wakeups and memory | Two-second idle window; raw macOS process resource counters, hardware timer IRQ deltas, guest frame counts and host RSS | Pending campaign |
| Input and command response | Single serial key echo plus a checked echo command; host monotonic timestamps | Pending campaign |
| Syscall, process, stream and storage costs | 128 checked ping calls, 128 checked 32-byte stream roundtrips, native WC launch/execute/reap, two-stage 128-byte pipeline, save acknowledgement and reopen; exact bytes after reboot | Pending campaign |
| Complete worst observed IRQ-masked span | Read-only callback counts/maxima cover only the scope below; raw CLI, already-masked and assembly spans still need instrumentation | Partial; local implementation remains |
| N1.5 throughput, latency, CPU, memory and queue baseline | Eight checked UDP and eight checked TCP exchanges; repeated existing concurrent TCP fault workload; host CPU, guest frame/static memory and receive-buffer/queue context | Pending campaign |
| Samples, spread, failures, correctness and budgets | Raw serial/event/manifest files; all samples plus min/median/max/range; retained full committed-source test output; evidence-derived candidate budgets | Pending campaign |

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
