# GenOS 0.56 verification record

The latest October 10 campaign adds complete native image admission before
allocation, with host/parser and live zero-budget evidence. The dated sections
below retain exact commits, passing gates and the four strict CPU/IRET failures.
Earlier entries retain their original scope and dates.

## December 27 reference boots

Every command that refused to run on QEMU 11.2.0 has now run on the pinned
`genos-q35-tcg-v4` environment: QEMU 11.1.2 with the pinned firmware.
[Results, failures and hashes](evidence/december-27-reference-boots/README.md)
are retained.

| Command | Result | Last commit |
| --- | --- | --- |
| `test-recovery`, including all `test-recovery-transfer` cases | Passed | `58b604d6` |
| `test-scripting`, `test-session-recovery` | Passed | `58b604d6` |
| `test-pipelines`, normal, jobs and validation boots | Passed after fixes | `58b604d6` |
| `test-console-modes`, `test_console_workflow.py` | Passed after a fix | `58b604d6` |
| `test-network`, `test-virtio`, `test-power` | Passed | `58b604d6` |
| `test_storage_selection.py`, `release_boot.py` | Passed | `58b604d6` |
| `perf_console.py`, three samples, no budget | Passed after a fix | `58b604d6` |
| `perf_console.py --budgets` with the v1 proposal | **Refused:** wrong profile | `58b604d6` |
| `test-protections`, 188 mapping-access cases in four CPU profiles | Passed | `f1f93a6e` |
| `release_protection.py` | Replayed 188 serial assertions | `f1f93a6e` |

### Defects these boots found

- **TCP refused new connections after a few back-to-back exchanges.** Blocking
  exchanges discarded the peer's final ACK for the previous close. All four
  LAST-ACK slots filled and the kernel refused the next request. The timing run
  failed on its sixth exchange. The receive path now settles that ACK, and a
  host test runs twelve consecutive exchanges.
- Pipeline tracing exceeded the harness's serial byte budget. The kernel now
  prints less; the budget is unchanged.
- The shell with the console-mode fixture exceeded its 32 KiB executable limit.
  The shell is smaller; the limit is unchanged.
- `test-pipelines` missed its 90-second boot deadline once under load. Quiet runs
  used 83 seconds. Job control now runs in its own boot, with the same deadline
  and no step removed. A first attempt at this fix was wrong and failed; its
  result is kept in the table.

### Still open

`perf_console.py` reports profile `perf-release-v2`, but the only budget file
is frozen for v1. The documented `--budgets` command, and the `perf-console`
step of `tools/qualification_run.py`, therefore cannot pass. A v2 proposal has to
be declared before a qualifying run. The section below still holds: two containment
failures, three unrun containment cases and the `test-xstate-metadata` failure. `cargo xtask test` has not run as one
invocation on this revision.

## December 27 guest boots

Clean `06c1203c` is the merged branch plus the fixes its first boots required.
**The environment is not the reference profile:** Homebrew QEMU 11.2.0 under TCG
and its bundled firmware, where `genos-q35-tcg-v4` pins 11.1.2 and other firmware.
These runs show current behavior. They do not close a gate that names the profile.
[Results and hashes](evidence/december-27-booted-host/README.md) are retained.

| Command | Result |
| --- | --- |
| `test-serial`, `test-memory`, `test-network`, `test-session-failures`, `test-sdk` | Passed |
| `test-release`, `test-diagnostics` | Passed in debug and release |
| `test-repeat 12 --jobs 3` | 12 of 12 fresh release boots passed |
| `test_storage_selection.py`, `guest_update.py` | Passed |
| All 48 protection cases of `test-protections` | Passed in every applicable CPU feature profile, run as separate cases |
| `test_irq_context.py`, `test_irq_cancellation.py`, `test_smp.py` | Passed |
| `test_fault_containment.py`, 43 cases | 38 passed, **2 failed**, 3 not run |
| `test-xstate-metadata` (at `c5ec1b19`) | **Failed**, as in earlier records: TCG reports zero FOP/FIP/FDP. Needs KVM |

The two containment failures are `initial-rip` and `nmi-iret`. Both repeat the
[recorded TCG failures](F14_RETURN_QUALIFICATION.md): TCG delivers the
noncanonical-RIP fault in user mode after IRET, and never delivers the second
NMI. Both need KVM. `user-rsp`, `syscall-borrow` and `mce-idle` were not run
because the host was short of disk space; they are pending.

### Defects the boots found

- Unknown system calls returned the ordinary denial under default-deny profiles.
  They now report an unknown call, so programs can detect a missing one.
- Three validation probes relied on the removed allow-everything profile. The
  heap, file and service-console probes now receive explicit authority. The
  service probe also asserts that a service cannot connect to itself.
- The DNS6 wire witness rejected guest-chosen transaction IDs.
- `test-diagnostics` stopped before the AAAA steps its own witness requires.
  It now runs all fifteen network steps.

### Refused outside the reference environment

The commands that check the pinned QEMU and firmware refused to run there. They
have since run on the reference environment; see
[the reference boots](#december-27-reference-boots).

Fault containment with `--cpu-backend kvm` needs an x86 Linux host. The long
`cargo xtask qualify` workloads have not been started.

## December 27 EA–EK merged host qualification

Ten engineering branches are merged on the local branch
`roadmap/codex-2026-12-27`. All results below are for clean `89a62a08` on macOS
arm64 with Rust 1.97.0. This table covers host checks only.

| Branch | Merged scope |
| --- | --- |
| EA storage | v3-to-v4 migration, full-volume serial transfer, offline upgrade and extraction |
| EB TCP | Active retransmission, MSS, fast retransmit, TIME-WAIT and requirement traceability |
| EC IPv6 | UDP6 sockets, `dns6`, RDNSS, neighbor and prefix lifecycle |
| ED memory | Dynamic RX and queue ownership, supervisor permission transactions |
| EF interrupts | IRET frame validation, latency spans and budget rejection |
| EG jobs | Two background pipelines, foreground delegation, session recovery |
| EH updates | Update metadata roles, ESP export and A/B loader selection |
| EI authority | Deny-by-default profiles, delegation, storage and egress budgets |
| EJ qualification | Resumable boot, lifecycle, pressure, 24-hour and 72-hour workloads |
| EK release | Release audit, dependency inventory and console release profile |

### Host results

| Check | Result |
| --- | --- |
| Rust workspace, including doctests | 1,195 passed, 0 failed |
| [Retained locked suites](evidence/december-27-merged-host/result.json) | 1,172 passed across the ABI, bootloader, kernel, shell and xtask, [full output](evidence/december-27-merged-host/host-tests.txt) |
| Python tooling suite | 527 passed |
| Growth import and provider features | 9 and 16 passed |
| Parser-stress tests | 19 passed |
| Parser stress, 100,000 iterations | Passed for seeds 0, 0x47454e4f53 and 0x47454e53 |
| Coverage fuzz, 10,000 runs, seed 47454 | ELF and handle targets passed with required growth |
| Formatting, Clippy for shipped targets, release `cargo check` | Passed |
| Documentation, release, TCP matrix, unsafe and ownership checks | Passed; 762 unsafe sites reviewed in 270 files |
| [F7.2 guarantee map](F72_GUARANTEES.json) | Consistent; 146 references resolve to the retained suites |
| `tools/test_pure_rust.py` | **Failed at setup.** Miri is not installed, so none of its checks ran |

On the first host run the guarantee map failed because it still pinned the
December 10 sources. It was then bound to a new retained run of `89a62a08`.
Two Clippy failures in test-only code predate this work and remain: the runtime's
`items_after_test_module` and the bootloader host test at `smp.rs:238`.
`tools/ownership_model/Cargo.lock` also still fails locked resolution.

### Guest status

The first boots are recorded under [December 27 guest boots](#december-27-guest-boots),
on a later revision that contains the fixes they required.

### Known risks

- The recovery buffer adds 2,117,632 static bytes.
- The first v3-to-v4 migration adds two publications. An image written by mixed
  versions can expose stale data to an old reader until it is migrated.
- The normal shell has 92 executable bytes left in its budget.
- A CPU without a random source keeps predictable ISNs and protocol identifiers.
- Storage budgets last for a process lifetime, not across restarts.
- The update loader checks hashes, not signatures, and trusts the ESP owner.
- Interrupt spans are upper bounds because they enclose some enabled execution.
- Default UEFI builds remain nondeterministic.

## December 10 local integration

The integration merge `dfef4aba` combines roadmap commit `2a7ad0ea` with
`main` at `9004d671`. The [clean host run](evidence/december-integration-host/result.json)
passed 1,054 tests across the ABI, bootloader, kernel, shell and xtask suites.
All 145 test references in the F7.2 map resolve to this execution.

The [console runs](evidence/december-integration-console/) passed interactive
debug and release boots and five additional fresh release boots. Each exercised
the shell, child-process lifecycle and persistent file I/O. The integer-state
validation image passed all five native proofs. The manifests record the source
and working-tree state for each boot. QEMU 11.1.4 and the expected firmware digest
were used. The frozen profile specifies QEMU 11.1.2.

A fresh [storage failure run](evidence/december-integration-console/storage-quarantine/manifest.json)
passed on clean `2e593e4e`. The harness validates the CPU, stream and service
faults in their respective phases, the failed persistent write, quarantine and
continued temporary-file and shell operation. The December 6 scheduled failure
on `main` remains a separate run. The 1,000-boot and 72-hour release gates are open.

## Original integration — 2026-09-08

PR #4 (quality gates), PR #6 (normalized exception entry), and PR #7 (GenOS 0.56 integration) are merged to main. This integration preserves the later GenOS 0.50–0.55 network/SDK work and adds CPU page protections and transactional memory construction. It advances the roadmap without claiming a finished or hardened operating system.

## Proven locally

- Pinned Rust 1.97.0 on Apple Silicon macOS, native QEMU 11.1.1 and EDK2.
- 140 Rust host tests and eight Python evidence-parser regressions pass.
- Formatting, documentation links, strict Clippy for every shipped target, and all CI release-target checks pass. The earlier kernel-binary lint failures are resolved.
- All eight original CPU exception cases pass: user/kernel divide error, invalid opcode, general protection and page fault.
- Six additional CPU protection cases pass with exact fault-address checks: user data/stack NX; kernel IDT/text write protection; SMEP execution; SMAP data access. The default CPU reports optional features absent, while these six probes use `-cpu max` and require both enabled.
- Native QEMU storage creation/restore, corruption/repair/read-only recovery, real serial input, concurrent TCP/loss/reordering, IPv6 SLAAC/DAD/echo and external SDK execution pass.
- Allocation injection fails all ten production process-construction allocation points and restores the live-frame baseline. Host tests cover every allocation in a branched supervisor clone, 1,025 reclaimed frames, and 20,000 randomized fragmented allocation/free operations.
- The normal user disk is separate from all corruption, benchmark and rollback fixtures. Validation packaging/boot errors also attempt production-image restoration and report restoration failure explicitly.

## Reproduction and evidence

`make test` runs the host and native system suite, including memory rollback and the six new protection cases. `cargo xtask test-protections` runs only those six cases. The existing exception workflow separately runs the original eight cases. The workflow definitions remain unchanged; expanded protection testing uses the existing build-and-boot entry point and artifact include patterns.

The CPU harness requires committed source and retains unique per-run manifests with commit, compiler/QEMU versions, fixture patch, image hash, command and serial output. Local evidence is under `build/exception-evidence/`; CI also retains `build/serial-protection-*.log` and `build/serial-protection-manifests.log`. System logs include `serial.log`, `serial-network.log`, `serial-sdk.log` and `serial-memory.log`.

The [development benchmark](PERFORMANCE.md) records the earlier GenOS 0.55 baseline (3.886-second median including firmware and validation work). It is not a current-release or comparative-performance claim. Re-measure with `make bench` on the current tree.

## Remaining limits

The original integration did not include a separate release-image boot; the continuation below closes that local evidence gap. CPU protection coverage does not establish physical-frame-wide W^X, missing-NX or mixed optional-feature VM proofs, emergency-stack guards/nesting, XSTATE, or physical hardware support. The allocator manages up to 8 GiB of usable frames across 64 regions; firmware-map truncation, larger metadata, per-owner frame tokens, sensitive-page scrubbing, contiguous allocations and SMP remain future work. Validation probes ran in normal development boot at the original integration; the continuation below separates those policies.

Production TCP/IPv6 sockets and DNS, identity and reviewed TLS, signed packages, general application launch, userspace graphics/accessibility, ACPI/SMP, xHCI/NVMe, suspend/resume and real-machine validation remain roadmap gates. Run the current console OS with `make run`.

The first integration CI run exposed stranded coalesced VirtIO RX completions. A production-driver queue test reproduced it: one IRQ with two used descriptors delivered only the first. RX now drains the announced bounded batch before waiting for another IRQ, preserves correct recovery accounting, and rejects impossible used-index advances. The existing regression budgets are unchanged.

After RX batching removed artificial delays, the native test exposed a second timing issue: the headless bootstrap used loop iterations as timer ticks, allowing a real network wait to expire before a host packet arrived. The bootstrap now uses the hardware/fallback timer while independently bounding work and elapsed time. The same network gate then observed real readiness wakeups and passed without relaxed budgets.

An intermittent Linux CI persistent-write failure did not recur in eight isolated native serial boots or the next instrumented CI run. ATA status tests did expose two concrete protocol errors: BUSY status could be treated as a completed error, and non-busy DRQ status could be treated as command completion. Those cases now wait correctly. Bounded polling and explicit command-error/timeout diagnostics remain; the exact cause of the earlier CI write failure was not established.

GitHub validation for PR #7: [CI](https://github.com/ErzenXz/GenOS/actions/runs/34171042822) and [exception proofs](https://github.com/ErzenXz/GenOS/actions/runs/34171042829) passed on the final reviewed branch head. The prior local main/history are retained in backup branches.


## Foundation continuation — 2026-09-08

The development branch now separates normal and validation startup, rejects
non-BSP/repeated entry, uses a kernel-owned boot stack, extracts endpoint authority
into a host-testable module, retains deterministic parser regressions, and checks
unsafe source context. It also adds a bounded repeat-boot command and independent
CI jobs, with a separate weekly long-validation lane.

Local evidence:

- `cargo xtask test` passed on immutable source `259a9cb`: storage creation,
  restore, torn-generation recovery, corruption/read-only behavior, serial input,
  networking and fault cases, external SDK execution, every process-construction
  allocation failure, all six CPU protection probes, and both normal boot profiles.
- All eight original CPU exception cases also passed on `5ea37bb`: user/kernel
  divide error, invalid opcode, general protection and page fault.
- All five BSP cases passed on `d0e1420`, including one/four-CPU normal boots,
  repeated kernel/table entry, and an explicitly injected non-BSP identity sample.
- Workspace host tests and strict linting pass, including nine newly executable
  endpoint tests and ordered normal-shell evidence parser tests. Python harness
  tests pass; the checked inventory retains 367 lexical unsafe/assembly sites.
- Parser/socket stress passed 100,000 mutations each for seeds 0 and
  `0x47454e4f53`, plus one million for seed 1, after replaying 12 retained corpus
  inputs and their 693 proper prefixes. The zero-slot socket case is a real
  minimized regression, not just a synthetic acceptance fixture.
- Five consecutive optimized interactive boots passed with fresh disposable
  volumes. Every boot checked missing validation fixtures, process
  launch/status/kill/reap, and persistent write/read. This is not 1000-boot evidence.
- `cargo xtask bench` passes using explicit validation policy and restores the
  normal image. Its report remains a validation-boot observation, with no
  cross-OS or normal-startup performance claim.

The new tests found two concrete bugs. Socket and endpoint slot decoding used an
eager subtraction before rejecting zero. The four-CPU firmware stack also exposed
a 228-KiB entry-frame stack probe that faulted before the first Rust statement;
[ADR 0005](adr/0005-owned-kernel-boot-stack.md) records the kernel-owned stack fix.
A separate release link failed because LTO could not combine the explicit kernel
code model with the precompiled core library; release builds now disable LTO.

Evidence remains under `build/`: `continue-*.log`, `bsp-evidence/`, ordered normal
boot manifests, and copied `final-foundation-evidence/` from the immutable system
run. Logs record the exact tested source. The new CI jobs and scheduled 1000-boot
lane have been configured but have not been executed remotely during this session.
The reference build remains experimental; F0-F7 are not collectively complete.

Final local check totals: **162 workspace Rust tests**, **25 Python harness
regressions**, and **2 parser CLI integration tests** passed. Strict Clippy passed
for the ABI, build tool, UEFI bootloader, kernel library, normal and validation
kernel binaries, runtime, init, both shell policies, and standalone parser harness.
The final normal-shell evidence parser additionally requires each command's own
echo before its response. Both normal profiles and a final committed release boot
passed that stronger check; success manifests now contain one unambiguous status.
The source change is `371a71c`; the build image remains an optimized normal image.

A machine-readable local summary is written to
`build/final-foundation-evidence/summary.json`, alongside retained serial logs,
fixture manifests, exception outcomes, repeat-boot evidence and entry disassembly.
The temporary verification checkout has been removed after copying its evidence.


## Next foundation slice — memory and terminal

Source `e5fefc7` adds zero-before-grant, scrub-before-release, IRQ-scoped allocator
access, stronger consistency checking, and read-only `mem` diagnostics. Source
`e77edd4` adds canonical pathname checks shared with VFS, executable namespace tests,
quiet normal terminal tracing, actual serial clearing and bounded `help` output.
The physical release interface explicitly requires its caller to own and retire
the grant; bitmap membership is not a replacement for owner tokens.

The complete `cargo xtask test` suite passed on `e77edd4`, including storage/network
failure cases, the external SDK, memory poisoning/scrubbing/rollback, nested IF
restoration, all six CPU protections and both normal profiles. Normal tests use
visible echoes/results and require memory usage to rise while a job is running
and return to its pre-launch baseline after teardown. Host checks now comprise
169 Rust tests and 25 Python tests; strict linting and the unsafe inventory pass.
Evidence is retained in `build/next-complete-qemu.log`, `build/serial-memory.log`,
`build/serial-normal-debug.log`, `build/serial-release.log` and their manifests.

The default runner now uses QEMU's serial multiplexer so its Control+A then `x`
exit sequence matches the test-session instructions. `docs/TERMINAL.md` records
what the terminal actually supports. General program launch, shell navigation and
job-control breadth, owner tokens, full concurrency and physical hardware remain
open. This is progress on the foundation, not a production-readiness claim.


The final BSP admission matrix and all eight original user/kernel exception cases
also passed on `a384f90`, along with another 100,000 retained-corpus parser mutations
and two parser CLI tests. This slice's log summary is in
`build/next-foundation-evidence/summary.json`. The generated inventory now records
376 lexical unsafe/assembly sites across 65 source files; that count is retained
review context, not a safety score.

Publishing the series was attempted, but GitHub rejected the branch push because
the connected OAuth app lacks the `workflow` scope required to update
`.github/workflows/ci.yml`. No draft PR was created, and the new CI jobs have not
run remotely. The tested commits remain on `update/normal-boot-hardening` locally.

## September 22 foundation implementation and verification

The complete `cargo xtask test` run passed on **`a3c5349`** using the frozen
`genos-q35-tcg-v3` candidate: Rust 1.97.0, QEMU 11.1.1, recorded EDK2 digest,
versioned machine/CPU, explicit boot devices and dual-stack network settings.
All six boot-memory rejection cases passed on that commit. The later
**`a7ab1d4`** changes only the BSP evidence parser/regression: CPUID's HTT-gated
package-capacity field may be unavailable on the single-vCPU model; it is not
an active-CPU count. All five BSP cases, eight original exception cases,
strict reference acceptance and ten repeated release boots passed on `a7ab1d4`.

Implemented contracts and scoped evidence:

- **F1.1, partial:** checked map decoding and retained boot/kernel/initrd coverage.
  Nine host tests and six actual VM rejection fixtures cover descriptor version,
  count, overlap, unretained initrd/kernel and command-line failure paths.
- **F1.2, partial:** eager private x87/MMX/XMM0–15/MXCSR state, clean construction,
  feature/control-register admission and soft-float kernel policy. A real Ring 3
  fixture passes two reuse rounds, six fresh snapshots, direct/yield syscalls,
  two faults, at least twelve timer preemptions and exact frame reclamation.
- **S1.1 implemented; S1.2/S1.3 partial:** uncertain outcomes, sticky quarantine,
  discarded dirty cache, last-acknowledged RAM reads and transactional mounting.
  Eight host tests include 176 before/after operation failures and 25 torn/recovery
  cases. The corrupt-storage guest proves mutation denial and preserved temporary
  data; it cannot acknowledge volatile `/USER` writes as durable.
- **F0.2/F0.4, partial:** versioned environment identity, explicit boot order,
  isolated firmware writes, fresh serial challenges, ordered/unique CPU evidence,
  retained failure output and independent malformed-handoff CI configuration.
  Remote enforcement and independent reproduction remain absent.

Validation totals: **197 Rust host tests**, **34 Python tests**, **2 parser CLI
tests**, and **100,000 parser mutations** with seed `20260922` passed. The full
QEMU suite includes storage create/restore/read-only/corruption/recovery, serial
input, DHCP/ICMP/DNS/HTTP/concurrent TCP and injected packet failures, the external
SDK application, memory hygiene and all ten construction rollback points, six
page-protection probes, and normal debug/no-NIC and release/network shell flows.
The additional eight exception cases cover user/kernel divide error, undefined
instruction, general protection and page fault. Strict Clippy, formatting,
Markdown links, whitespace and unsafe inventory checks pass. The inventory's
403 lexical sites in 72 files are review context, not a safety score.

Each of the ten final release boots requires real command echoes/results,
persistent file operations, launch/status/kill/reap, a live-frame increase and
return to baseline, and a fresh serial challenge. This does not satisfy the
proposed 1000-boot gate or sustained single-boot soak. No R1/R2/R3 promotion occurs.

The campaign retained and corrected failures: an MMX oracle compared reserved
high bits; duplicated validation helpers exceeded the shell text budget; the
exported SDK omitted its new ABI module; and VM profile assumptions hid firmware
boot selection and disabled IPv4. The corrected VM snapshots boot-image writes
and explicitly enables both network families. Measured loaded-host firmware
startup near twenty seconds justified using the existing sixty-second storage
watchdog; that watchdog is not a performance target. The BSP parser correction
does not relax the one-admitted-CPU requirement. Original failure logs remain local.

Evidence is indexed in `build/roadmap-foundation-evidence/summary.json`. Main logs
under `build/` are `roadmap-foundation-complete.log`, `roadmap-boot-memory.log`,
`roadmap-bsp-verified.log`, `roadmap-exceptions.log`,
`roadmap-reference-qualification.log` and `roadmap-repeat-boots.log`. Per-case
patches, source/image/firmware identities and serial logs remain in
`build/boot-memory-evidence/`, `build/bsp-evidence/`, `build/exception-evidence/`
and `build/normal-evidence/`. These are local results; the new CI configuration
has not run remotely. GenOS test VMs were stopped after verification.


## Frame ownership and stack hardening — 2026-09-22

The complete `cargo xtask test` suite, six boot-memory rejection cases, five BSP
admission cases, eight original user/kernel exception cases, and strict
`cargo xtask test-reference` passed on **`2df68f5`** in a clean detached checkout.
The four new kernel-stack fault cases and the new Ring 3 memory-snapshot case
also passed on that commit. The strengthened six-case ELF rejection campaign
passed on **`f5b1aac`**, requiring actual QMP guest-shutdown evidence. That later
commit changes only the ELF test harness, its tests and documentation: kernel,
bootloader, ABI, userspace and reference-profile sources are identical to `2df68f5`.

| Delivered slice | Executable evidence | Remaining boundary |
| --- | --- | --- |
| Bounded kernel ELF plan before allocation/copy | 14 host tests; actual debug/release images accepted; six malformed staged images rejected by the real loader, before kernel entry, with explicit guest shutdown | Firmware allocation/map/exit fault campaign, authenticity and other firmware implementations |
| Seven kernel stacks with fourteen guards | Four host geometry tests; all guard mappings checked during boot; four exact CPU fault/CR2/controlled-halt cases | High-water measurements, guard-skipping, same-IST/NMI nesting and return faults |
| Owner/generation frame grants and user mapping pins | Seven host tests; production VM probe rejects foreign, stale, aliased, pinned and active-root operations without erasing owned bytes; all ten allocation rollback points reclaim exactly | Kernel direct-map W^X, sharing, DMA/reference retirement, quotas and SMP |
| Immutable reports per open handle | Five host tests plus real Ring 3 interleaved seven-byte reads, stable stat/EOF, stale-handle denial and two full-capacity close/reuse cycles | Dedicated process-death-with-open-snapshot CPU case and broader pressure policy |

The snapshot VM measured **1043 → 1053 → 1043 live frames**: launching a held
process changed the second report while the first retained its exact original
contents; kill/reap restored the live-frame baseline. The ordinary shell and ABI
remain unchanged. The owned allocator now has a separate 8192-live-grant limit
(32 MiB including page tables), while the bitmap still covers up to 8 GiB of
usable pages in 64 ranges. Its ledger uses at most 328,000 bytes; worst-case
lookup/IRQ latency is not qualified. These bounds are part of the delivered
contract, not a claim of general memory scalability.

Current local totals: **228 Rust host tests**, **58 Python tests**, **2 parser CLI
tests**, and **100,000 parser mutations** with seed `20260923` passed. The parser
run also replayed the 12-input corpus and 693 proper prefixes. Strict Clippy for
the changed kernel/loader/tool modules and all shipped user targets, formatting,
Markdown links, whitespace and unsafe-context checks pass. The updated inventory
records **419 lexical sites in 80 source files**; it is review context, not proof
that all unsafe assumptions are discharged.

The full integration suite covers storage creation/restore/corruption/recovery,
serial input, DHCP/ICMP/DNS/HTTP/concurrent TCP and injected packet faults, external
SDK execution, memory hygiene/ownership/rollback, six CPU page-protection cases,
and normal debug/release shell workflows. The additional CPU/handoff matrices
plus the eleven new guard/ELF/snapshot cases provide **36 scoped case manifests**;
the full suite and strict reference run retain **four normal-boot acceptance
manifests**. This is not a sustained soak or a 1000-boot result.

Review caught an active-root mapping rollback risk: intermediate translations
could remain cached after failed construction. The mapper now requires an
inactive root before any mutation. Review also caught an evidence gap: QEMU
exit zero with `-no-reboot` could mean a reset. ELF tests now subscribe to QMP
before starting the guest, require `guest=true`/`reason=guest-shutdown`, reject
reset/panic/host exits, and bound message sizes, counts, deadlines and the
EOF/process-exit race. All six cases passed with the stronger oracle.

One initial isolated host invocation failed before boot because an inherited
`SDKROOT` selected SDK stubs incompatible with its host linker. Repeating the
campaign with the normal project environment and Python 3.14.7 passed; the
failed log/manifest remain retained. This does not resolve independent host-SDK
reproduction or the other F0.5 requirements.

Evidence is indexed in `build/roadmap-hardening-evidence/summary.json`. The copied
clean-checkout campaign and all its logs/manifests are under its `core/` directory;
new guards, explicit-QMP ELF rejections and diagnostic handles are under
`guards/`, `elf/` and `snapshot/`. The index also records test totals, hashes,
source identities and retained earlier failures/superseded evidence. Original
per-case source paths remain in immutable manifests; fixture archives/checkouts
are temporary and their retained copies supply the lasting local record.

Eleven independent guard/ELF/snapshot CI cases are configured in
`.github/workflows/foundation-hardening.yml`. They have not run remotely; the
previous workflow-scope publication restriction remains unresolved. No release
promotion occurs: GenOS remains Experimental, and the roadmap now names the
remaining alias, sharing/device, CPU/stack and console-platform work explicitly.

## September 23 kernel-and-console checklist: 40 of 100

The [roadmap](../ROADMAP.md) retains the original 100-entry kernel-and-console
checklist from `98c8b38b809f5948edf4d90cc672f22a3013bde4`, when 26 entries
were checked. `python3 tools/console_progress.py` verifies every original criterion
line against `tools/console-progress-baseline.json` and reports **40/100 (40%)**:
33/60 kernel foundations, 5/8 bounded-storage criteria, 2/19 application/terminal
criteria and 0/13 console-qualification criteria. The newly checked IDs are F0.4,
F1.3, F1.5, F2.1, F2.2, F3.3, F3.5, F5.5, F6.3, F7.1, F7.3, S1.2, S1.3 and S1.4. This is a
criterion count, not an estimate of effort, release readiness or safety.

The clean full-suite source was **`34756d1`** (`1026634` contains the final
network-validation race fix). Kernel and bootloader source has not changed since
the independently tested `ff3ab1e` foundation commit. `cargo xtask test` and
`cargo xtask test-reference` both passed on `34756d1`; the strict reference run
matched Rust 1.97.0, QEMU 11.1.1, firmware SHA-256
`33090cc07675baa5190d9f1e84bf5176b33bcbfa9bacac522961150cdb6dbb2a`
and `genos-q35-tcg-v3`. The full run retained ten passing validation VM manifests,
six exact CPU protection fault results, and normal debug/release acceptance;
strict reference repeated the two normal modes with a clean-source guard.
`build/forty-percent-evidence/summary.json` indexes and hashes the fourteen
passing VM manifests and primary logs.

| Scoped evidence | Retained location and result |
| --- | --- |
| Full integration and strict normal reference | `build/forty-percent-full-34756d1.log` and `build/forty-percent-reference-34756d1.log`; four passing normal manifests under `build/normal-evidence/` |
| Stack containment | `build/stack-guard-evidence/1790077416619100000/`; all 16 cases passed, including fourteen exact guards, seven usage readings and a 12-KiB compiler frame crossing into its guard. Validation remaining stack budget exceeded 4 KiB |
| CPU admission and ISA | `build/cpu-feature-evidence/1790078218598487000/`; all 18 kernel-lane cases passed. Actual FXSR/SSE-disabled QEMU variants fault in firmware before GenOS, retained separately as unsupported platform failures in `build/cpu-feature-summary-ff3ab1e-7d6a383.json` |
| Physical aliases, copying, quotas and local TLB | Three hardware alias faults passed in `build/forty-percent-alias-campaign-ff3ab1e/summary.json`; the production memory lane passed with exact pressure, copy and translation-reuse markers in `build/forty-percent-memory-786c602.log` and the clean full run's `serial-memory` manifest |
| Transactional storage | `build/storage-fault-evidence/1790077462740587000/manifest.json`; 606 production-seam fault images independently decoded, including loss, reordering, both-generation corruption and repeated repair failures. Physical power loss remains outside the model |
| Pure Rust checks | `build/pure-rust-evidence/1790078228643094000/manifest.json`; pinned Miri ran 53 selected production tests and the ownership model explored 3,257,436 sequences / 19,248,492 transitions through depth six. Neither covers the whole kernel |
| Buildable series and compatibility | Four intermediate source commits independently linked validation images in `build/forty-percent-buildable-series/`; [COMPATIBILITY.md](COMPATIBILITY.md) inventories twenty public boundaries and the candidate's rollback/limitations plan |

The complete host workspace run passed **263 Rust tests** (14, 9, 2, 7, 185 and
46 across its test binaries); Python discovery passed **75 tests**. The earlier
100,000 parser-mutation run with seed `20260924`, twelve corpus inputs and 693
prefixes is in `build/forty-percent-parser-stress.log`. The target-appropriate
strict Clippy commands, formatting, documentation links and unsafe inventory
checks pass. The refreshed lexical inventory has **434 sites in 85 source files**;
the latest two-source diff only shifted locations, and an inventory is not an
unsafe-boundary soundness review.

Several failed diagnostic runs remain retained. The full-suite attempt on
`507c4c6` reached network validation but timed out because its required HTTP
proofs never occurred (`build/validation-evidence/1790151186977092000/network/`).
Further targeted runs showed two timing assumptions: the validation shell
rejected a TCP socket that had already reached ESTABLISHED, and the host HTTP
helper read an accepted nonblocking socket as though its immediate `WouldBlock`
were an empty request. `1026634` accepts CONNECTING or ESTABLISHED, explicitly
switches accepted sockets to blocking mode with a bounded read timeout, and adds
a delayed-request host regression. Both network variants then passed in the
full suite. Earlier exact-parser failures and their reruns remain in unique
`build/validation-evidence/` directories; no failing manifest was promoted.

The ordinary persistent volume `build/genos-data.img` was never a fault fixture:
its SHA-256 before and after qualification was
`8175ce14b173824cf267dafa82a9f1284019eb9ce9de9682ac15e047aa27b57a`.
All GenOS test QEMU processes were stopped. The tested image is a normal release
image; `build/image-mode.txt` records its mode and paths.

GenOS remains **Experimental**. Remote required-check publication is still blocked
by the GitHub credential's missing `workflow` scope; there is no PR or independent
reproduction from this campaign. F1.2/F1.4, sharing/DMA/raw-reference lifetime,
F4/F5 shared-state audit, S2 storage growth, general C1–C5 terminal work,
coverage-guided fuzzing, 1000 boots and sustained qualification remain open.
The 40% count does not promote R1, R2 or R3.

## September 23 dependency and format slices

The presentation dependency change is isolated in `7bba26f` and `d396ba9`;
`3e55272` refreshes unsafe source locations without adding/removing a lexical
unsafe construct. The new dependency checker and three host regressions passed,
as did 78 Python checks, 185 kernel library tests, strict reference acceptance
and normal image builds on clean `3e55272`. Its reference log is
`build/fifty-f4-reference-3e55272.log`. The checker rejects direct authority
imports and mutable authority borrows in presentation. This closes the scoped
F4.3 direction rule, not the shared-global or unsafe-boundary audits.

Normal release startup dependency probes on `1be308b` used the exact
`genos-q35-tcg-v3` environment, a snapshot-backed boot image, no persistent
data image and no host test service. Both missing-storage cases and the
NIC-present/no-server case passed with clean source: manifests are
`build/startup-dependency-evidence/1790154609065598000/no-controller/manifest.json`,
`build/startup-dependency-evidence/1790154613151646000/empty-controller/manifest.json`
and `build/startup-dependency-evidence/1790154616967327000/nic-no-server/manifest.json`.
They reached the Ring 3 prompt in about two seconds and completed fresh
`echo`/`net`/`mem` exchanges within four seconds under the declared 60-second
deadline. No host network service or data volume was attached.
The first no-controller exploratory manifest is explicitly `invalid`: the old
harness closed its serial log before its reader thread stopped. The corrected
harness joins the reader before closing logs, records reader failures, and has
two negative/order host tests. No VM was left running.

[ADR-0008](adr/0008-bounded-littlefs-growth.md) now selects pinned littlefs for
the *next* storage provider after comparing the specific console workloads,
space/write amplification, RAM, recovery, reuse/licensing and host tooling.
The [primary-source review](research/2026-09-littlefs-format-decision.md) verified
the tag, static-buffer API, format behavior and important GenOS-side quota and
device-sync obligations. Its status remains Proposed; no C code or new media
format has been integrated. S2.2 and S2.3 remain open.

On clean `1be308b`, 187 kernel library tests, 80 Python regressions, normal
release acceptance and strict debug/release reference acceptance passed after
the serial data guard and prompt state change. The exact strict run is
`build/fifty-reference-1be308b.log`; the unsafe inventory still has 434 lexical
constructs, now across 87 source files after adding a pure prompt-state module.
The output sink accepts printable ASCII data only; terminal controls are sent
only by explicit UI operations. A separate clean `ae143d8` VM fixture changes
only delayed INIT hold output, not the production presenter. It emitted
`BACKGROUND\x1b[2J\rATTACK` while `echo PENDING` was partly typed; the serial
transcript displayed `BACKGROUND?[2J?ATTACK`, restored `genos> echo PENDING`, and
showed one `PENDING` result only after Enter. Its source patch, build/image/
firmware identities, exact QEMU command and serial hash are retained at
`build/terminal-safety-evidence/1790154885972713000/manifest.json`. This closes
the scoped C2 display/encoding item. Cursor editing and paste decoding are
evaluated separately below; shell syntax and general job ownership remain C2/C3 work.

## September 23 terminal input gate

Source **`264dc0a`** separates bounded serial byte/escape decoding in
`kernel::serial_keys`, fixed-capacity Ring 3 line editing in
`genos_shell::editor`, and plain command classification in
`genos_shell::parser`. The active serial path sends keyboard events only to the
live console process; background waiters cannot steal a typed line. New key
codes are additive under experimental ABI 18. The shell's validation image
remains under its unchanged eight-page RX/one-page data and guarded-stack
layout: the shell package alone uses size optimization, with measured
validation `.text` **28,489 bytes**, 4,279 bytes below the 32 KiB link bound.

`build/terminal-editing-evidence/1790156875159464000/manifest.json` retains
the clean source, reference environment, release image and exact QEMU command,
serial/stderr hashes and ten passing normal-boot exchanges. They cover cursor
insertion/delete, history, Home/End/Right/Backspace, command completion,
bracketed paste without newline submission, invalid escape rejection,
cancellation, an 80-byte full line with rejected suffix, timed-out prefix
cancellation and recovery. Unit tests exercise decoder prefix/paste exhaustion
and editor bounds/history/draft/completion. The complete `cargo xtask test`
suite passed on this exact clean commit in `build/fifty-editor-full-264dc0a.log`,
including storage/network/SDK, all ten construction failure cutoffs, six CPU
protection faults and both normal modes. Strict clean-source reference
acceptance passed in `build/fifty-editor-reference-264dc0a.log`. The refreshed
inventory records **423 lexical sites across 91 files**; moving editing out of
`static mut` access removed eleven lexical unsafe blocks, without making the
remaining sites reviewed or safe.

The terminal still has no quoting, working directory, general named program
launch, file-name completion or job-control signal transfer. Unbracketed raw
paste cannot be distinguished from typed Enter and is documented as such.

## September 23 architecture and test-wiring audit

[ADRs 0009–0012](adr/README.md) record the currently implemented native ABI,
single-BSP scheduling/IRQ division, device/coordinator ownership and GFS2
snapshot contract. Each states the chosen trade-off, denied/failure behavior,
compatibility and rollback path, evidence and limits. They are **Proposed**
records on this local branch, not accepted release contracts. The existing
[compatibility inventory](COMPATIBILITY.md) retains the public-boundary
migration/downgrade plan; [USERSPACE.md](USERSPACE.md) now distinguishes the
actual serial commands from kernel-invoked validation modes and reports ABI 18.

`python3 tools/test_kernel_test_wiring.py` compares every standalone kernel
test file containing `#[test]` with `cargo test -p kernel --lib -- --list`.
All **48** named tests from exception, IPv6, network and storage files were
listed under the production-module paths; a synthetic missing name fails its
negative check. Network and storage use host mock devices only at the driver
boundary while compiling the production protocol/commit modules. This
evidence closes the local F4.5 documentation/wiring item, not an unsafe-site,
shared-global, whole-kernel, remote-CI or independent reviewer audit.

## September 23 construction and teardown audit

Commit `ed8574f` and [CONSTRUCTION_FAILURES.md](CONSTRUCTION_FAILURES.md)
cover the current BSP supervisor split, user-root/page mapping, partial ELF and
stack construction, process reaping, file/process/socket handles and RAM VFS
node construction. A one-page supervisor split now restores its original parent
entries, retires translations, and releases new child tables before returning
an error. Failed process and handle rollback no longer discards teardown
results. Completed supervised children are reclaimed before their slots are
removed. An oversized RAM VFS create/overwrite/append preserves the prior
namespace and bytes; its new host test passed with the 192 kernel library
tests. `SDK.ELF` is loaded directly from the initrd and excluded from the
512-byte RAM VFS seed path.

On this source, `cargo xtask test-memory` passed all ten production process
allocation cutoffs with `leaked_frames=0` in
`build/fifty-construction-memory.log` and `build/serial-memory.log`.
`cargo xtask test-protections` passed six exact-address CPU fault probes on
clean `ed8574f` (`build/fifty-construction-protections-ed8574f.log`).
`cargo xtask test-reference` passed the clean pinned reference check and both
normal debug/release boots
(`build/fifty-construction-reference-ed8574f.log`). The standalone SDK boot
passed (`build/fifty-construction-sdk.log`), and the isolated network lane
passed, including the no-HTTP-server boot at 27,504 ms against its 30,000 ms
budget (`build/fifty-construction-network-retry.log`, retained manifest
`build/validation-evidence/1790159262951016000/network-without-http/manifest.txt`).

The combined `cargo xtask test` command did **not** pass end to end during
this audit. An earlier candidate exposed an SDK boot-seed panic, which was
fixed and verified. The final code's retry timed out in the no-HTTP-server
validation boot at 30,000 ms after
entering its passive listener wait loop. Its failed manifest remains at
`build/validation-evidence/1790159034059994000/network-without-http/manifest.txt`.
The subsequent isolated network rerun passed without changing code or the
budget. This variability remains open under F6/F7 reliability and timing work;
it is not a clean whole-suite claim. F3.4 covers the audited existing
constructor/teardown boundaries, not future C1 mapping/heap growth or DMA/SMP.
The unsafe-inventory diff for this change identified only the two expected
modified `paging.rs` unsafe blocks (root admission and supervisor splitting);
the lexical total remains **423 sites in 91 files**. The reviewed source-context
baseline was refreshed and `check_unsafe.py --check` plus its 11 scanner tests
pass. This is inventory maintenance, not the F4.4 unsafe-boundary review.

## September 23 complete 1000-boot release lane

The clean detached source `7b8caa921d860e7f1904c74577fa13f63550f144`
ran `cargo xtask test-repeat 1000` to exit zero. The last lines are
`NORMAL_BOOT_REPETITION_PROGRESS completed=1000 requested=1000` and
`NORMAL_BOOT_REPETITION_OK completed=1000 requested=1000`. Every fresh QEMU
release boot completed the visible `uname`, launch/status/kill/reap and
persistent-file workflow. No first failure occurred.

The complete log, 1000 distinct manifests and all 2000 serial/QEMU output
files were copied into `build/fifty-repeat-evidence/7b8caa9/`. The log SHA-256
is `200127ce2b0316fb682cacaf90a2eaa54b45f44ca27269ad485833b8e6624772`;
the unchanged release image SHA-256 is
`806f6095d7586020a3455547b4e7c23e90a44eaa89d9210e255a0a66f48c1b59`.
Every manifest reports clean source, `genos-q35-tcg-v3`, the pinned firmware
SHA-256 `33090cc07675baa5190d9f1e84bf5176b33bcbfa9bacac522961150cdb6dbb2a`,
QEMU 11.1.1 and Rust 1.97.0. The test used the disposable
`genos-data-repeat-test.img`, not the user's `genos-data.img`.

`tools/audit_repeat_boots.py` passed on the copied evidence. It requires every
ordinal 1–1000 exactly once in both the ordered log and manifests, a single
final completion marker, distinct run IDs, clean source, one release/profile/
firmware/image identity, and hashes of every retained serial and QEMU log.
Eight host tests reject missing, duplicated, dirty, changed-image, failed and
tampered-log evidence. The runtime source directories (`bootloader`, `kernel`,
`userspace`, `crates`) have no diff from the tested commit on this branch; later
commits in the series update only evidence tooling and documentation.

This closes F6.5's configured fresh-boot lane only. It does not substitute for
F6.6's 10,000 lifecycle cycles and proposed 24-hour single-boot pressure, C5's
72-hour mixed console workload, physical-device qualification or remote CI.

## September 28 bounded CPU context and FP qualification

Source `b9ca7fd` adds private DS/ES/FS/GS selector images, neutral kernel selectors
on entry, initialized/read-back zero FS/GS bases, null LDTR, disabled hardware
debug control, and explicit denial of unowned SYSCALL/SYSENTER entry. The kernel
continues using the CPUID-gated aligned 512-byte FXSAVE64 fallback and soft-float.
The public ABI, IRET frame and storage/ELF formats are unchanged. The register
inventory, ownership, failure and rollback contract is in [CPU_STATE.md](CPU_STATE.md)
and [Proposed ADR-0013](adr/0013-bounded-user-cpu-context.md). Companion `00b7647`
refreshes the lexical source inventory to **436 sites across 92 files**; it does
not establish a whole-kernel unsafe review.

All hardware evidence below identifies clean tested commit
`00b76473bd37381f59dcb2893189ccdb159eb255`, Rust 1.97.0, QEMU 11.1.1,
`genos-q35-tcg-v3` and the pinned firmware digest. Instruction extension cases
name their explicit `max`/Intel-vendor variants. Later documentation commits
do not change the tested runtime source.

### Passing local gates

- Workspace tests passed, including **194 kernel library** and **46 xtask** tests;
  **90 Python** regressions passed. Normal and validation kernel Clippy, the
  remaining workspace/target strict lint commands, Markdown links, test wiring,
  formatting and unsafe-inventory checks passed. The deterministic parser harness
  passed its 12 corpus inputs, 693 truncations and 25,000 mutations. Logs are
  `build/cpu-context-workspace.log`, `build/cpu-context-python-host.log` and
  `build/cpu-context-parser.log`.
- **`cargo xtask test` passed end to end**, including serial persistence/input,
  read-only/recovery/failed storage, network with/without HTTP, standalone SDK,
  all ten process allocation cutoffs, six CPU page-protection faults and normal
  debug/release interaction. Its log is `build/cpu-context-full-qemu.log`, SHA-256
  `4fc1f496ead6bdc86d1dc5d7a85f28c6396b29a09fdcec50e6fd441ca77ba346`.
  The no-HTTP lane completed in **26,154 ms** within its unchanged 30,000 ms
  deadline, manifest `build/validation-evidence/1790598770730387000/network-without-http/manifest.txt`.
- **`cargo xtask test-reference` passed**, with exact environment acceptance and
  both normal images on the clean source. Log `build/cpu-context-reference.log`
  has SHA-256 `39b247c8994d8d8c09ebf667845c13991ff3b7e947b75c0bb113120ee2f070a3`.
  Normal manifests are `build/normal-evidence/1790599041191199000/normal-debug/manifest.txt`
  and `build/normal-evidence/1790599052701768000/release/manifest.txt`.
- The six-process production-loader fixture passed private selectors, FS/GS-relative
  zero-base reads, direct/yield syscalls, **14 actual preemptions**, two pending
  unmasked x87 exceptions across scheduling, exact user #MF, fresh state on reuse
  and frame-baseline reclamation. The retained full serial manifest is
  `build/validation-evidence/1790598627594908000/serial/manifest.txt`, image SHA-256
  `65870f625e071be1cfb4704420b68a8f6c53a86ebd6ea9d82d12df107fa14786`.
  The exact additional marker is
  `USER_CPU_CONTEXT_OK processes=6 selectors=ds,es,fs,gs bases=zero pending_mf=2 fresh=6 reclaimed=true`.
- Separate actual user/kernel **#MF** probes passed their termination/reclamation
  and deliberate-halt contracts. Manifests are
  `build/exception-evidence/user-mf/1790598600000044000/manifest.json` and
  `build/exception-evidence/kernel-mf/1790598809420084000/manifest.json`.
- All **21 admission/ISA/inherited-state cases** have passing isolated evidence
  on this commit. The new cases are
  `build/cpu-feature-evidence/1790598810762730000/isa-syscall/manifest.json`,
  `build/cpu-feature-evidence/1790598827229821000/isa-sysenter/manifest.json` and
  `build/cpu-feature-evidence/1790598843707246000/aux-inherited/manifest.json`.
  The last explicitly poisons/read-backs all three base MSRs and enables a user-code
  breakpoint before invoking the unchanged production reset and reaching the
  normal shell without a fault. The two older absent-FXSR/SSE firmware failures
  remain separate unsupported platform cases; they were not rerun or relabeled.

### Retained failures and qualification gaps

The 18-case existing-CPU campaign returned nonzero on WRPKRU. It delivered the
correct user #UD, but both healthy peers exited before the fault, violating the
unchanged fault-before-peer-exit proof. That failed manifest is retained at
`build/cpu-feature-evidence/1790598838944690000/isa-wrpkru/manifest.json`.
An isolated rerun passed without any code or budget change at
`build/cpu-feature-evidence/1790599079187708000/isa-wrpkru/manifest.json`.
Thus every selected case has a strict passing run, but the initial combined
campaign was not clean; its ordering variability remains F6/F7 work.

Strict user/kernel **#XM qualification failed**. User DIVSS 0/0 returned to exit
254, and the kernel probe printed `KERNEL_EXCEPTION_PROBE_RETURNED`; neither
delivered vector 19. The failed manifests are
`build/exception-evidence/user-xm/1790598615949421000/manifest.json` and
`build/exception-evidence/kernel-xm/1790598827102328000/manifest.json`.
The separate diagnostic replay at
`build/exception-evidence/user-xm/1790598859984439000/manifest.json` also remains
failed, retaining its exact source patch, image identity and `init.elf`. Disassembly
confirms LDMXCSR/STMXCSR/XORPS/DIVSS; exit 253 is produced only when MXCSR is
**`0x1f00` before and `0x1f01` after** the operation. This observes unmasked
invalid status without a delivered trap on the pinned TCG binary. The architecture
contract requires a real #XM; a flag or software-injected vector cannot close it.

Another qualified CPU/emulator/accelerator is needed for SIMD exception delivery
and containment. The strict cases and configured independent jobs remain failing
until that evidence exists. General TLS/debugger interfaces, larger feature/physical
profiles, exhaustive FP/flag interactions and F1.4 nested/return-fault containment
remain open. No R1/R2/R3 or engineering release level advances. The frozen console
checklist remains **50/100**; this closes a bounded F1.2 implementation/evidence
slice, not the entire F1.2 criterion or a new checklist entry.

## September 28 nested entry and return containment

Runtime source `1da63a8aec563ff9874e9b632fd3ec6a04dcffab` adds a single-BSP
assembly entry claim, redirects all five live IST slots while Rust owns its
frame, and halts nested entries and #DF before Rust or CPU-state helpers. Normal
and nonlocal returns restore original tops and clear the claim last. Native
CS/SS/RIP/RSP/RFLAGS validation denies unsupported return state; supported MCE/MCA
CPUs enable/read back CR4.MCE and treat #MC as fatal. The contract and transient
assembly windows are in [FAULT_CONTAINMENT.md](FAULT_CONTAINMENT.md) and
[Proposed ADR-0014](adr/0014-terminal-entry-ownership.md). Seven stacks and fourteen
guards, the public ABI, frame layout and storage formats are unchanged.
The refreshed lexical inventory records **443 sites across 93 files**, without
claiming a whole-kernel unsafe review.

All following VM runs retain clean source identity, Rust 1.97.0, QEMU 11.1.1,
`genos-q35-tcg-v3`, firmware digest, source fixture, image hash and exact command.
Later source commits below change harness contracts, metadata and documentation;
the kernel runtime remains the one introduced in `1da63a8`.

### Passing local gates

- **196 kernel library tests**, **46 xtask tests**, the remaining workspace tests
  and **97 Python regressions** passed. Formatting, strict Clippy for normal and
  validation kernels and every shipped target, documentation links, test wiring
  and unsafe-inventory checks passed. The parser stress harness passed 12 corpus
  inputs, 693 truncations and 25,000 mutations. Logs include
  `build/fault-containment-workspace.log`, `build/fault-containment-xtask-host.log`,
  `build/fault-containment-python-final.log` and `build/fault-containment-parser.log`.
- **`cargo xtask test` passed end to end** on clean
  `03f99aaa3f53915a5b1a7f46a8174b2e3f60913d`: persistence/input, read-only/recovery/
  failed storage, both network lanes, the standalone SDK, all ten process
  allocation cutoffs, six exact-address CPU protection faults and normal
  debug/release interaction. Log `build/fault-containment-full-rerun.log` has
  SHA-256 `cf554c3c735e5cb59d411a90cefb56b334ffc376ee77df9c382edd6b644df682`.
  The no-HTTP lane completed in **23,292 ms** within its unchanged 30,000-ms
  deadline, manifest
  `build/validation-evidence/1790602795718194000/network-without-http/manifest.txt`.
  Its full serial CPU fixture still reports **14 actual preemptions**, private
  selectors, pending #MF, clean reuse and exact frame reclamation at
  `build/validation-evidence/1790602650600806000/serial/manifest.txt`.
- **`cargo xtask test-reference` passed** on clean
  `18c11b64817c90b9ae8ca96e88377110284f6e77`, with exact environment acceptance and
  both normal images. Log `build/fault-containment-reference.log` has SHA-256
  `ee431a63551ae178560e285ab4e6dfba401b637d118211519ce6dab88a018f2f`.
  Manifests are `build/normal-evidence/1790603084328655000/normal-debug/manifest.txt`
  and `build/normal-evidence/1790603095647961000/release/manifest.txt`.
- **All 16 stack cases passed** on clean
  `823a7d4f96863f84089c35067661c8e7d1ad8f9c`: fourteen guard faults, the multipage
  compiler probe and every stack's usage/margin proof. Manifests remain under
  `build/stack-guard-evidence/1790601890773123000/`; the log
  `build/fault-containment-guards.log` has SHA-256
  `848c62b2573cdbb89b1323a474d8ac8c423b98d9b60f2e3e29db818b1244a280`.

### Fault and return matrix

The current nineteen-case harness has **seventeen passing cases** across the
exact clean commits below. Software denials require their own marker and forbid
CPU exception frames; they do not count as hardware #GP/#SS delivery.

| Cases and outcome | Tested source and retained evidence |
| --- | --- |
| IRQ #PF, syscall #GP, same-IST #PF, IRQ NMI/#MC, #MC-handler #GP; all nested terminal paths preserve the active Rust stack | `1da63a8`; `build/fault-containment-evidence/1790601712399422000/{irq-pf,syscall-gp,exception-pf,irq-nmi,irq-mce,mce-gp}/manifest.json` |
| Initial bad CS at IRET, real #DF, first NMI/#MC; deliberate terminal/kernel halt with guest still running | `1da63a8`; same campaign's `{initial-cs,double-fault,nmi-idle,mce-idle}/manifest.json` |
| Invalid initial flags halt before user entry; user NT is rejected, terminated and reclaimed while healthy peers finish | `1da63a8`; same campaign's `{initial-flags,user-nt}/manifest.json` |
| Syscall bad CS faults at exact IRET with kernel SS null | `333fad9a858caed6b92d3c561a40814cd31c42d3`; `build/fault-containment-evidence/1790602406603034000/syscall-cs/manifest.json` |
| IRQ bad CS faults at exact IRET after entry release | `333fad9`; `build/fault-containment-evidence/1790602444242311000/irq-cs/manifest.json` |
| Successful IRET inside the active NMI handler unblocks a second external NMI; child uses the terminal stack and never enters Rust | `333fad9`; `build/fault-containment-evidence/1790602480168845000/nmi-reentry/manifest.json` |
| Invalid initial RSP and SS halt before user entry, with no fabricated CPU exception | `18c11b6`; `build/fault-containment-evidence/1790603054161364000/initial-rsp-reject/manifest.json` and `build/fault-containment-evidence/1790603069309838000/initial-ss-reject/manifest.json` |

External events retain the complete QMP transcript: `inject-nmi` delivers vector
2, and the accepted monitor `mce 0 0 0xb200000000000000 0x5 0x0 0x0` delivers vector
18 after production CR4.MCE admission/readback. These are external emulator CPU
events, not software INT substitutes. Terminal evidence checks exact vector,
parent/error/CR2, stack address and active-window order. Return faults require
saved RIP to equal the linked IRET site. Every fatal proof also requires QEMU to
remain running after the explicit halt, rejecting reset, exit or a paused guest.

### Retained failures and corrected assumptions

The first seventeen-case campaign on `1da63a8` returned nonzero: twelve cases
passed and five failed. All failed manifests and serial/QMP logs remain under
`build/fault-containment-evidence/1790601712399422000/`.

Two failures remain strict qualification gaps:

- **`nmi-iret`:** the first real NMI reaches an invalid-CS IRET and a nested kernel
  #GP (`error=0x38`, parent 2) halts on the terminal stack. QMP accepts the second
  NMI, but no second vector 2 arrives before the unchanged 60-second deadline.
  QEMU 11.1.1's [IRET helper source](https://gitlab.com/qemu-project/qemu/-/raw/v11.1.1/target/i386/tcg/seg_helper.c)
  clears NMI blocking only after the return helper succeeds. This accounts for
  the observed difference from [Intel's instruction contract](https://www.intel.com/content/dam/www/public/us/en/documents/manuals/64-ia-32-architectures-software-developer-vol-2a-manual.pdf),
  which unblocks NMI even when IRET faults. The separate successful-IRET control
  passes second-NMI containment; it does not close this failed-return requirement.
- **`initial-rip`:** corrupting the post-validation return RIP to
  `0x0000800000000000` delivers #GP after the target context is loaded: CPL 3,
  CS `0x33`, saved RIP equal to the bad address. It terminates all three fixture
  processes and fails isolation; the required kernel-origin #GP at IRET is absent.
  The same QEMU source commits target RIP/CS without the required canonical-RIP
  check. The strict saved-IRET-site requirement remains; no later fault is relabeled
  as a correct return-instruction fault.

The other three initial failures were fixture/parser mistakes:

- **`syscall-cs`:** the actual #GP and IRET address were correct, but the parser
  incorrectly required interrupted kernel SS `0x10`. Long-mode interrupt entry
  sets it to null. The corrected exact-null requirement has its own negative
  host test and the clean passing rerun listed above. The original failure remains.
- **`initial-rsp` / `irq-rsp`:** the fixtures incorrectly assumed loading a bad
  target RSP must produce #SS at IRET. The Intel operation loads that value;
  #SS's stack-address checks concern memory accesses. The observed later user
  #PF and kernel #GP are retained, without claiming these runs prove an emulator
  defect or the intended return-instruction requirement. These cases were retired
  from the active matrix and replaced with production software rejection of
  invalid initial RSP/SS; they were not retroactively marked passed.

The first full suite on `823a7d4` also failed its 120,000-ms network deadline:
DNS/HTTP/API/timeout/diagnostic proof records were absent even though passive TCP
and the console finished. Manifest
`build/validation-evidence/1790602053543341000/network/manifest.txt` and log
`build/fault-containment-full.log` are retained. The network lanes passed unchanged
in isolation at `build/validation-evidence/1790602259627794000/network/manifest.txt`
and `build/validation-evidence/1790602285933206000/network-without-http/manifest.txt`;
the later complete suite passed too. Concurrent VM load is a possible contributor,
not an established root cause. No timeout, marker, ordering or network budget was
relaxed. An additional test attempt started with uncommitted evidence-parser
changes was stopped and retained in `build/fault-containment-uncommitted-attempt.log`;
it is excluded from qualification. The successful retry began on clean `03f99aa`.

Another qualified emulator/CPU is needed for the two remaining IRET boundaries,
as well as the earlier #XM gap. The nineteen independent workflow jobs retain
failures, but workflow publication and remote execution remain unestablished.
No R1/R2/R3 or engineering release level advances. **F1.4 remains unchecked** and
the frozen checklist remains **50/100**. Physical corruption, terminal-stack/UART
failure, unrecoverable CPU shutdown, second #MC with MCIP active, arbitrary storms,
SMP and general NMI/machine-check recovery remain excluded.

## October 10 CPU/scheduler extraction and published verification

Clean source `d603c555b08490d204a04bf5af554c0bc89080bd` extracts the native
twenty-word CPU frame/initialization/return admission into `cpu_context`, and the
bounded process/socket round-robin policy into `scheduler`. Process-owned bounds,
active-root checks, dispatch and cleanup stay with the coordinator. Five context
tests cover exact assembly offsets, fresh registers, all 65,536 selector values,
each flag bit and executable/stack boundaries. Five scheduling tests cover every
ready subset, bounded equal service, idle/invalid selections, wakeup batches and
empty/singleton/overflow boundaries. No ABI or frame layout changed.

Local results on Rust 1.97.0/macOS arm64:

- **288 workspace tests passed**, including 206 kernel tests. The standalone
  parser CLI tests passed; seed zero completed 100,000 mutations plus the twelve
  retained seeds and 693 truncations. These remain mutation stress, not
  coverage-guided fuzzing.
- Strict lint passed for host tooling/ABI, bootloader, kernel normal and validation
  features, and userspace normal/validation targets. Normal release and validation
  images linked. Formatting, module dependencies, documentation links and the
  unchanged 443-site unsafe inventory passed.
- `cargo xtask test-release` and the **complete `cargo xtask test` suite passed**:
  interactive normal debug/release boots; file/serial and storage recovery/failure
  paths; network and no-HTTP policy; external SDK execution; allocation rollback;
  and all six CPU page-protection probes. Per-run manifests remain under
  `build/normal-evidence/`, `build/validation-evidence/` and
  `build/exception-evidence/`; combined logs are retained in
  `build/october10-foundation/`.
- The complete nineteen-case containment matrix had **seventeen passes and two
  failures**, `nmi-iret` and `initial-rip`, with all per-case manifests/logs/patches
  under `build/fault-containment-evidence/1791664971063150000/`. The separate user
  #XM run timed out after its probe returned and the isolation check failed;
  its evidence remains under
  `build/exception-evidence/user-xm/1791664863842719000/`. These are retained
  qualification failures, not green results.

These VM runs used **QEMU 11.1.2**, with the pinned machine/CPU arguments and
matching firmware digest. Every manifest records `reference_environment_match=false`
and `reference_mismatches=qemu_version`. The actual reference preflight rejected
this version. These are portability results; the `genos-q35-tcg-v3` profile was not
changed and no new exact-reference qualification is claimed.

The OAuth credential now has `workflow` scope. The branch was published as
[draft PR #9](https://github.com/ErzenXz/GenOS/pull/9). All **sixty GitHub Actions
checks completed on exact head `d603c55`: 56 passed and four failed**:

- [CI](https://github.com/ErzenXz/GenOS/actions/runs/38084730259) passed all sixteen
  jobs, including the complete build/boot lane and all six independent boot-map
  cases.
- [Exception entry](https://github.com/ErzenXz/GenOS/actions/runs/38084730268)
  passed its source/evidence jobs and ten exception cases; user/kernel #XM both
  failed their exact exception-delivery deadlines.
- [Foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38084730265)
  passed 28 cases; `initial-rip` reported failed containment and `nmi-iret` timed
  out without its required second-NMI result. All matrix jobs ran independently.

Check-run metadata binds these results to PR head `d603c55`; the archived source
manifests correctly identify GitHub's synthetic merge commit
`0f11f21f709d432d2e1a99718ba545ad55dfa428`. Its parents are the unchanged `main`
`a4432b8` and `d603c55`. Both the synthetic merge and reviewed head have tree
`fdf1299b4bdce3a35d33c89d85a14de1f4a6d61b`; a fetched `refs/pull/9/merge` and
`git diff --exit-code d603c55 FETCH_HEAD` independently confirmed identical source
content. This is exact reviewed-tree evidence with two explicit commit identities.
The follow-up workflow change checks out the PR head explicitly, records actual
HEAD/tree separately from the event commit, and retains the full per-run QEMU
manifests. Its next-head remote results must be tracked separately.

The failed remote logs and their downloadable fixture/serial/manifest artifacts
remain retained. Linux jobs are independent clean portability builds, not another
reviewer's reproduction of the pinned macOS reference environment.

`main` now requires all sixty context names bound to GitHub Actions App ID 15368,
strict base freshness and administrator enforcement. Force pushes/deletion are
disabled; no approval-count rule was added. The API mutation was read back and
compared field-for-field. The [versioned policy and read-only audit](CI_POLICY.md)
preserve this contract, exact-head execution and failure outcomes; negative tests
reject weakening, missing/duplicate/stale/wrong-app/skipped results and overwrites.
The execution audit at `build/ci-policy-evidence/d603c55-complete-audit/` reports
`required=60 executed=60 failed=4`; `--require-success` fails on those four lanes.
This closes **F0.3 only**, moving the original checklist to **51/100**.

F0.1 remains open: no merge, green candidate, independent reference review, R1/R2/R3
designation or engineering release promotion occurred. The remaining F1 CPU
qualification failures, F3/F4/F5 ownership work, coverage/soak runs, storage and
application/console roadmap requirements still apply. Historical missing-workflow
statements above describe earlier attempts and are superseded by this dated result.

## October 10 native image admission before allocation

Kernel change `3648625722ed0a3067a85eb8cafb88d2f0972942` moves whole-image native
ELF admission into the allocation-free `kernel::native_image::Plan`. Its private
ten-page plan borrows exact file slices and validates every segment before
`build_process` creates an owner or root. The paging adapter retains partial-root
rollback for later allocation/mapping errors. Fixed addresses, the eight-page
executable limit, sixteen initial ABI data bytes and executable-memory entry
policy remain unchanged. This advances F4.1; process state, mapping/stack
construction, lifecycle, syscalls and remaining handle decomposition stay open.

Host checks cover the loader source and corrected harness. The complete VM
suite used clean source `08552989539962a4bc7f8b6e45d57e6db7fa4fdf` (the same
kernel plus a corrected evidence ordering rule):

- **296 workspace tests passed**, including 214 kernel tests and eight new native
  admission tests. All 107 Python tests and the two parser CLI tests passed.
  Strict lint passed for the changed kernel host/bare-metal normal/validation,
  xtask and parser targets. Formatting, documentation links, module direction
  and the reviewed 443-site/96-source lexical inventory passed.
- Seed zero passed **100,000 mutations**, fourteen retained corpus inputs and
  **17,109 proper-prefix truncations**. The new `native-elf` target calls the
  production admission API and checks borrowed slices, unique bounded pages,
  W^X, executable/data limits and entry mapping. Valid and late-W+X seeds are
  retained; both freshly linked INIT and shell images were accepted in replay.
  This remains deterministic mutation stress; F6.2 coverage-guided work is open.
- The **complete `cargo xtask test` suite passed**: storage create/restore and
  read-only/recovery/failure phases, real serial input, network and no-HTTP
  policy, external SDK execution, memory rollback, all six exact-address CPU
  protection probes and interactive normal debug/release boots. The latter
  exercise process launch/status/kill/reap and persistent file I/O. All eighteen
  per-run manifests passed; their paths/hashes are indexed in
  `build/native-image-evidence-index.json`. Combined output remains in
  `build/native-image-system-tests-corrected.log`.
- The memory manifest at
  `build/validation-evidence/1791666492084345000/serial-memory/manifest.txt`
  requires exact `NATIVE_IMAGE_PREFLIGHT_OK` results: late W+X rejection with
  allocator budget zero, valid-image OOM with that same budget, and an unchanged
  live-frame baseline. All ten later process-construction allocation cutoffs
  still restore the baseline. Normal images exclude the new test marker.

The first local run on `3648625` failed because the new harness ordering rule
incorrectly placed preflight before memory hygiene. The guest emitted the genuine
preflight result after hygiene/IRQ restoration, and the harness rejected that
order. The failed manifest/log remain at
`build/validation-evidence/1791666303709328000/serial-memory/`. The follow-up
`0855298` fixes the order and tests omissions, duplicates, swaps, embedded proofs
and forged fields; the complete rerun above passed. This was a harness defect,
not a passed run or a relaxed guest budget.

These local VM runs use QEMU 11.1.2 and matching firmware. Their manifests retain
`reference_environment_match=false` for the QEMU version difference; the frozen
11.1.1 profile remains unchanged. No new exact-reference qualification is claimed.

Published head `9efd3faf4621e98da87d8567d0e76cc828db47e8` completed all sixty required
checks: **56 passed, four failed**. Its failed fixture artifacts now identify that
exact PR head directly; they are retained under `build/remote-evidence/9efd3fa/`.
The read-only audit at `build/ci-policy-evidence/9efd3fa-complete-audit/` reports
`required=60 executed=60 failed=4`; the retained required-success replay fails.

For native-loader head `0855298`, [exception entry](https://github.com/ErzenXz/GenOS/actions/runs/38086301918)
and [foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38086301911)
again retain user/kernel #XM, `initial-rip` and `nmi-iret` failures. All four
artifacts explicitly name `0855298` and remain under
`build/remote-evidence/0855298/`. The main
[CI workflow](https://github.com/ErzenXz/GenOS/actions/runs/38086301909) passed all
sixteen jobs, including the complete remote QEMU suite. The final read-only audit
at `build/ci-policy-evidence/0855298-final-audit/` reports all sixty required
checks executed: **56 passed and four failed**. Its required-success replay fails;
the earlier pending audit is retained separately. Passing remote QEMU artifacts
remain under `build/remote-evidence/0855298/passing-qemu/`. These Linux runs are
independent portability execution, not a pinned-reference reviewer sign-off.
Draft PR #9 remains unmerged and the roadmap stays **51/100**, Experimental.
No R1/R2/R3 or whole-roadmap completion is claimed.

## October 10 scoped current-process access and storage quarantine

Committed head `5ec29419f07e94018a6cae07a9c557328c9dffd6` replaces the raw global
mutable-process reference with a scoped `ContextSlot` publication and borrow
boundary. The admitted BSP suspends its owner reference through the user slice;
assembly field pointers preserve that publication pointer's provenance. Rust
entry callbacks require IF clear and reject reentrant access before dereference.
Syscall action handling is separate from the entry adapter. This advances part
of F4.1/F4.2/F5.3; it does not audit every mutable global or enable SMP.

- All **303 workspace unit tests**, plus a compile-fail borrow-escape doctest,
  **108 Python tests** and strict lint for the affected host/target builds passed.
  The reviewed lexical inventory records **454 sites across 97 sources**.
- The complete pinned Miri campaign passed **60 selected tests**, including seven
  scoped-slot cases with strict provenance and assembly-field pointer sequencing.
  Native allocator stress also passed. The clean-source manifest is
  `build/pure-rust-evidence/1791667448914843000/manifest.json`; hardware/assembly
  and the wider kernel are outside its scope. The ownership model was unchanged
  and was not rerun in this Miri-only campaign.
- Real Ring 3 syscall reentry reached exactly one production
  `CPU_LOCAL_ACCESS_REJECTED policy=halt`, without executing the nested callback,
  resuming boot, faulting or stopping the VM. The passing manifest is
  `build/fault-containment-evidence/1791667450075041000/syscall-borrow/manifest.json`.
  This is software ownership denial. Its first manifest used an overly broad
  generic CPU-fault scope label; the harness metadata has since been corrected.
- The complete `cargo xtask test` suite passed all eighteen per-run manifests on
  clean `5ec2941`. The index and hashes are in `build/5ec2941-system-evidence-index.json`;
  combined output is `build/context-slot-system-tests.log`. Storage/serial,
  network/no-HTTP, SDK, memory preflight/ten rollback cutoffs, six CPU protections,
  and normal debug/release terminal/process/file workflows all executed.

Actual `main` protection was strengthened from sixty to **sixty-one** required,
App-bound checks without changing any other protection. The readback is retained
at `build/ci-policy-evidence/context-slot-policy-1791667447650837000/`.
[Remote CI](https://github.com/ErzenXz/GenOS/actions/runs/38087489395),
[exception entry](https://github.com/ErzenXz/GenOS/actions/runs/38087489386) and
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38087489400)
completed all sixty-one required lanes on `5ec2941`: **56 passed, five failed**.
The new borrow lane passed; existing user/kernel #XM, `initial-rip` and `nmi-iret`
qualification still failed. Selected success/failure artifacts remain under
`build/remote-evidence/5ec2941/`; the retained audit at
`build/ci-policy-evidence/5ec2941-first-audit/` verifies enforcement/execution,
not a green candidate.

The fifth failure, build/boot, exposed a distinct recovery-consumer bug. On a
fresh volume, a real `ATA_COMMAND_TIMEOUT phase=complete` caused production
`PERSISTENT_STORAGE_QUARANTINED outcome=not-published`. The kernel correctly
published a 75-byte read-only report; the validation shell accepted only short
legacy records and exited 243. Exact failed serial/image/source evidence remains
at `build/remote-evidence/5ec2941/first-ci-qemu/validation-evidence/1791667524460902066/serial-persistence-create/`.
The later shell fix recognizes both complete quarantine outcomes and checks
persistent write/manage/namespace denial plus RAM-file readability, without
requiring seed files that fresh-volume creation never acknowledged. Three host
parser tests reject incomplete, unknown, duplicate and inconsistent records.
Kernel quarantine and ATA polling budgets are unchanged; the timeout's underlying
cause is not fixed by this consumer correction.

The new independent storage-create-failure fixture injects an error only at
`AtaIo::write`. Actual branch protection was strengthened to **sixty-two** required
checks; full before/after readback, request and response hashes remain at
`build/ci-policy-evidence/storage-startup-policy-1791668406611523000/`.
Its first local attempt on `cb380ab` failed before boot because the plain archive
had no Git metadata required by the serial runner. That failed manifest remains
at `build/storage-startup-evidence/1791668393276058000/manifest.json`; it is not
runtime failure or passing qualification. The disposable checkout correction
retains the archived commit identity and tests that uncommitted/untracked caller
content cannot enter the fixture.

Local QEMU remains 11.1.2 with matching firmware and explicit reference mismatch;
these are portability runs, not pinned-reference or independent-review sign-off.
The roadmap remains **51/100**, Experimental, with draft PR #9 unmerged.

On clean shell-fix head `cb380ab976dd99c459d7413502d927e1bfa8dee3`, all
**306 workspace unit tests** plus the borrow-escape doctest passed; the complete
system suite again passed all eighteen per-run manifests. The latter are indexed
with hashes in `build/cb380ab-system-evidence-index.json`, with combined output
in `build/storage-startup-system-tests.log`. Strict host, normal shell and
validation shell/kernel lint passed. The reviewed inventory now contains
**454 sites across 98 sources**, with no additional unsafe construct in this fix.

The disposable-checkout correction on `18fc1d5` booted successfully and its inner
serial runner passed, but the outer wrapper incorrectly rejected the validation
boot's three deliberate earlier CPU faults. Its failed manifest remains at
`build/storage-startup-evidence/1791668666156778000/manifest.json`. The corrected
wrapper validates exactly the expected user #PF and two pending-x87 #MF frames,
matching termination identities and order, all before the storage injection;
any extra, malformed, reordered or later fault fails. The original failures
are retained rather than relabeled as passes. **114 Python tests** now pass,
including immutable checkout identity and these deliberate-fault boundaries.

A fresh run passed on clean
`f00c130f022b7ac2e123da7d43b6a67c8675ffa6`. Its manifest is
`build/storage-startup-evidence/1791668762445626000/manifest.json` and retains the
single-method fixture diff, archive hash, environment, command, per-run image
hashes, serial log and fresh runner nonce. The guest proves one failed fresh-volume
write, not-published quarantine, persistent mutation denial, readable session RAM,
completed headless validation and a responsive Ring 3 terminal. No healthy durable
creation/restore or later fault is accepted. A separate live scoped-borrow rerun
passed on `18fc1d5` with the corrected software-denial scope label at
`build/fault-containment-evidence/1791668667329612000/syscall-borrow/manifest.json`.
These are bounded regressions, not physical-device, complete CPU or release
qualification.

## October 10 immutable boot-image publication

`b7ef0562f2815220a78f1f9a8e32c4e1f509aabd` replaces INIT/shell global integer
address/length pairs with `boot_image::ImageSlot`. A single atomic claimant
publishes the original immutable boot-lifetime slice; readers acquire a complete
pointer/length pair without waiting. Replacement is rejected, and both image
registrations validate complete native admission before publication. Shell boot
now rejects invalid registration before any user launch. Each actual launch
still validates its plan and retains existing failure cleanup.

Five host tests cover absence, original pointer/length identity, replacement
refusal, empty publication and competing publishers with different lengths.
A compile-fail doctest rejects temporary input. The only shared-slice
reconstruction preserves pointer provenance and is documented at its boundary;
eight former adapter unsafe blocks are replaced by one, with no new unsafe
Send/Sync. After source review the lexical inventory records **447 sites across
99 source files**. This is a scoped F4.1/F4.2 improvement, not completion of the
mutable-global audit or kernel SMP support.

- **311 workspace unit tests**, **two compile-fail doctests**, **114 Python tests**
  and strict kernel host/normal/validation target lint passed. Logs remain in
  `build/boot-image-host-tests.log`, `build/boot-image-python-tests.log` and
  `build/boot-image-*-clippy.log`.
- The immutable pinned Miri campaign passed **65 selected tests**, including all
  five image-slot cases and all seven scoped-process cases, with strict provenance
  and seed one. Native allocator stress also passed. Its exact source/archive,
  toolchains, commands, per-module counts and hashes are retained at
  `build/pure-rust-evidence/1791669043221279000/manifest.json`.
  The concurrent case covers its recorded schedule, not all interleavings.
  The bounded ownership-model lane was unchanged and not rerun.
- The production fresh-volume failure regression passed with the typed images;
  its manifest is `build/storage-startup-evidence/1791669043221279000/manifest.json`.
  It retains one deliberately failed device write, sticky not-published quarantine,
  denied persistent mutations, readable RAM session data and responsive shell
  under the unchanged runner deadline and nonce contract.

- The complete `cargo xtask test` system suite passed all **eighteen** per-run
  manifests on clean `b7ef056`. Hashes/paths are indexed in
  `build/b7ef056-system-evidence-index.json`, with combined output in
  `build/boot-image-system-tests.log`. Both image registrations execute through
  storage create/restore/read-only/recovery/failure, serial, network/no-HTTP,
  external SDK, ten construction allocation cutoffs, all six protection probes
  and normal debug/release process/file workflows. No source changed during
  the full campaign.

The earlier storage-fix head `cb380ab` completed all sixty-two required checks:
**57 passed and five failed**. Its new fixture failed before boot on missing Git
metadata; the main remote build/boot suite passed. The retained final audit is
`build/ci-policy-evidence/cb380ab-final-audit/`, with passing main QEMU artifacts
under `build/remote-evidence/cb380ab/passing-qemu/` and the failed storage fixture
under `build/remote-evidence/cb380ab/storage-startup/`.

Published head `91695700a3bc0e99d39b21e5147d799710f90e24` completed all sixty-two
required checks: **58 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38088962062) passed every
job, including the full remote build/boot suite. The corrected storage-create
failure and scoped-borrow lanes both passed in
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38088962097).
Strict `initial-rip`/`nmi-iret` and
[user/kernel #XM](https://github.com/ErzenXz/GenOS/actions/runs/38088962076)
qualification still failed. Selected success/failure artifacts and passing main
QEMU artifacts remain under `build/remote-evidence/9169570/`. The read-only audit
at `build/ci-policy-evidence/9169570-final-audit/` verifies enforcement and complete
exact-head execution, reports all four failures and does not certify green
verification. Its required-success replay is retained separately and fails.

The newer typed-image change has the local qualification above; remote execution
of its published head must be evaluated separately. Local QEMU 11.1.2/firmware
identity and mismatched reference status remain explicit. No pinned-reference,
independent-review, general SMP, complete F4/F5 or release qualification is
claimed. Roadmap remains **51/100**, Experimental, and PR #9 stays draft/unmerged.

## October 11 CPU-local paging publication and refusal

`d451c63efaaa1e8e6dd2d66a979197f220a0db06` replaces three raw paging globals
with `cpu_paging::CpuPaging`. Initialization publishes a complete permanent/active
root pair only after checking the actual CR3. Bootstrap and sealed phases are
irreversible; bootstrap mapping/guard edits close when sealing succeeds, and
private root admission requires sealing. Every root activation retains the live
grant and interrupt exclusion checks, validates admission before MOV CR3, and
checks the resulting CR3 before publishing the active root. A refused observation
halts with IF clear before dispatch, reclamation or interrupt restoration.

The host module contains no unsafe code and grants no page-table authority. Its
seven tests cover initialization, competing publishers, permanent-root identity,
phase boundaries, invalid roots, mismatched observations and repeated switching.
The competing-publisher case covers its recorded schedule, not every interleaving.
The adapter still requires one owning CPU and excludes NMI/emergency mutation;
this does not establish SMP support. Eight former unsafe blocks were removed.
The reviewed lexical inventory now records **439 sites across 100 source files**.

- **318 workspace unit tests**, **two compile-fail doctests**, strict kernel
  host/normal/validation target lint and the complete system suite passed on clean
  `d451c63`. All **eighteen** per-run system manifests are indexed with hashes in
  `build/d451c63-system-evidence-index.json`; combined output is retained in
  `build/cpu-paging-system-tests.log`. The campaign includes storage creation,
  restore, read-only/recovery/failure, serial, network/no-HTTP, external SDK,
  construction preflight and ten allocation cutoffs, all six protection probes,
  and normal debug/release process/file workflows. Source remained unchanged
  during the campaign.
- Pinned strict-provenance Miri passed **72 selected tests**, including all seven
  paging-state tests, on clean `d451c63`. Native allocator stress also passed.
  Exact source/archive, toolchain, commands, per-module counts and hashes remain
  at `build/pure-rust-evidence/1791670144159484000/manifest.json`. The separate
  ownership-model lane was unchanged and was not rerun.
- **120 Python tests** pass after the refusal-oracle refinement in
  `28da1b84235c166105686a0287c8473a74631b92` (119 before that refinement).
  Logs are `build/cpu-paging-host-tests.log`,
  `build/cpu-paging-python-tests-final.log` and
  `build/cpu-paging-*-clippy.log`. No Rust source changed after `d451c63`.

The new disposable active-root fixture passed first on clean `d451c63`, with
manifest `build/cpu-paging-evidence/1791670144159483000/manifest.json`, and again
with the stricter oracle on clean `28da1b8`, with manifest
`build/cpu-paging-evidence/1791670507348493000/manifest.json`. It changes only the
observation supplied to the production publisher after a real private CR3
activation. Actual CR3 must equal the target; the injected observation differs
by exactly one page, and the previous root must differ from the target. The
only accepted serial tail after arming is the exact hardware-mismatch halt
record. Partial preemption, syscall, exit, image launch or other continuation
fails. QMP subscribes before starting the paused VM and retains raw commands and
messages; exactly one resume and a final running status are required, and reset,
shutdown, stop, watchdog and guest-panic events fail. Buffered messages and guest
exit are checked again after the final status. This demonstrates software refusal
of a falsified observation after real activation, not a hardware CR3 failure or
CPU exception qualification.

The production fresh-volume write-failure regression also passed on clean
`28da1b8`: `build/storage-startup-evidence/1791670507345838000/manifest.json`.
It retains sticky not-published quarantine, denied persistent mutations,
readable session RAM and responsive Ring 3 shell under the existing nonce and
deadline contract. The underlying remote ATA timeout cause remains unresolved.

The independent `Foundation active-root-observation` lane raises the versioned
required-check contract to **63**. Main branch protection was updated and read
back with every other policy field preserved; before/request/response/after
records and hashes remain in
`build/ci-policy-evidence/cpu-paging-policy-1791670145255164000/`.

The previous published head `1e07788701bca9175d505939ccbfa827a1250f0f` completed
all **62 then-required checks: 58 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38089505340) passed every
job, including the complete remote build/boot suite. Scoped-borrow and
fresh-volume failure passed in
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38089505312),
while strict initial-RIP/NMI-IRET and
[user/kernel #XM](https://github.com/ErzenXz/GenOS/actions/runs/38089505320)
qualification failed. Artifacts remain under `build/remote-evidence/1e07788/`.
The retained read-only audit at `build/ci-policy-evidence/1e07788-final-audit/`
uses that head's historical 62-check contract and verifies policy/execution,
not green verification. It predates the 63-check policy update; the new head's
remote execution must be evaluated separately.

Local QEMU 11.1.2 has the retained firmware identity but differs from the frozen
11.1.1 reference profile. These manifests explicitly record that portability
mismatch. No reference profile, strict CPU requirement or release level was
relaxed. Complete F4/F5, independent review, CPU qualification and later roadmap
work remain open: **51/100**, Experimental, with PR #9 draft/unmerged.

## October 11 IRQ-shared input ownership

`3ed61890818a2c2ea489bee67a6ffcc97ab5e90f` groups the legacy PS/2 queue, keyboard
decoder, partial mouse packet, pointer and bounds behind one private scoped
adapter. IRQ and coordinator operations, including all observations, mask IRQs
before publishing the permanent original pointer through `ContextSlot`.
Higher-ranked access cannot return a state borrow; both guards end before prior
IF restores. Reentry refuses before dereference rather than waiting. IRQ entry
and optional boot-only controller configuration unconditionally require IF
clear. IRQ work remains at most one ready byte, polling at most eight; the
boot-only mouse configuration retains bounded waits and its existing missing
error-propagation limitation. NMI/emergency input access and other CPUs remain
excluded. This is not an SMP lock or completion of F4/F5.

The pure `input_state` module has six tests covering absent-byte status,
interleaved keyboard/mouse state, overflow ordering with pointer progress,
motion/button coordinates, degenerate dimensions and integer-boundary motion.
Pointer initialization now clamps degenerate dimensions and movement saturates
before clamping. The reviewed inventory records **433 sites across 101 sources**:
five unsafe blocks and one unsafe helper removed, with no new unsafe Send/Sync.

- **324 workspace unit tests**, **two compile-fail doctests**, **125 Python tests**
  and strict kernel host/normal/validation target lint passed. Logs are
  `build/input-ownership-host-tests.log`, `build/input-ownership-python-tests.log`
  and `build/input-ownership-*-clippy.log`. An initial harness self-test found
  duplicate fixture installation was accepted; the fixture now refuses a second
  installation before mutation. That failed self-test remains separately in
  `build/input-ownership-harness-tests.log`; the final full Python suite passes.
- Pinned strict-provenance Miri passed **78 selected tests**, including all six
  input-state cases, on clean `3ed6189`. Native allocator stress also passed.
  Source/archive, toolchain, exact commands and per-module log hashes remain at
  `build/pure-rust-evidence/1791671056479360000/manifest.json`. The separate bounded
  ownership-model lane was unchanged and was not rerun.
- The complete system suite passed all **eighteen** manifests on clean `3ed6189`:
  storage creation/restore/read-only/recovery/failure, serial, network/no-HTTP,
  external SDK, memory preflight/ten allocation cutoffs, all six actual protection
  probes and normal debug/release process/file workflows. Source did not change
  during the campaign. Paths/hashes are in `build/3ed6189-system-evidence-index.json`,
  with combined output in `build/input-ownership-system-tests.log`.

The real delayed-input fixture passed on clean `3ed6189`, with manifest
`build/input-irq-evidence/1791671056479347000/manifest.json`. QMP subscribed before
guest startup and acknowledged one keyboard `a` down event during a deliberately
extended production input borrow. A serial handshake then released the window.
While IF was clear, the guest observed a ready keyboard byte, unchanged IRQ count
and empty queue. After the adapter retired its borrow/publication and restored
IF, the actual production IRQ delivered exactly one `a`. Peek/pop/depth proved
queue retirement; nested coordinator observations/polling preserved an already
clear IF and the outer enabled state. The fixture then halted, with a final
running QMP status and no reset, stopped VM, fault or continued boot. Its retained
diff inserts only the window and call, leaving controller reads, decoder, queue,
adapter, PIC acknowledgement and entry assembly intact. This covers one delayed
keyboard schedule, not mouse hardware, exhaustive nesting, complete workload
latency or allocator/device-completion schedules. See
[input ownership](INPUT_OWNERSHIP.md) for caller obligations and scope.

`Foundation input-irq-deferred` is the new independent required lane, raising
the contract to **64**. The initial policy update succeeded on the server, but
its wrapper rejected GitHub's retained check-array order; that failed wrapper
manifest remains at
`build/ci-policy-evidence/input-irq-policy-1791671341105558000/manifest.json`.
A separate fresh readback verifies all 64 app-bound checks and every policy
field, comparing only the two order-insensitive check arrays canonically. Its
before/request/response/after evidence and hashes remain at
`build/ci-policy-evidence/input-irq-policy-readback-1791671378516534000/`.
No other enforcement field changed; strict freshness and administrator
enforcement remain required.

The previous published head `656fe0e4926963e380060803e91e07d6866ebf05` completed
all **63 then-required checks: 59 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38090919613) passed every
job, including the complete remote system suite. The new root-observation,
scoped-borrow and fresh-volume failure lanes passed in
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38090919577).
Strict initial-RIP/NMI-IRET and
[user/kernel #XM](https://github.com/ErzenXz/GenOS/actions/runs/38090919673)
still failed. Artifacts remain under `build/remote-evidence/656fe0e/`; the
read-only exact-head audit at `build/ci-policy-evidence/656fe0e-final-audit/`
verifies policy and execution using that historical 63-check contract, not green
verification. Its required-success replay fails and remains at
`build/ci-policy-evidence/656fe0e-required-success/`. Both predate the 64-check
policy update. The input change's remote execution must be evaluated separately.

Local QEMU 11.1.2 remains portability evidence with the retained firmware hash;
the frozen 11.1.1 profile and strict CPU requirements are unchanged. The underlying
remote ATA timeout is unresolved. Broader ownership/decomposition, interrupt
timing, CPU qualification, independent reference review and later roadmap work
remain open. Roadmap stays **51/100**, Experimental, and PR #9 draft/unmerged.

## October 11 scoped physical memory state and initialization

`fb8600931085209ad1d4f72d96edb098c1136778` replaces separate raw allocator,
grant-ledger and fault-counter access with one permanent in-place `MemoryState`.
Its private `ContextSlot` adapter masks IRQs before publication/access and retires
both guards before restoring caller IF. All observations share that scope.
Higher-ranked callbacks cannot return a state borrow; nested access refuses
before dereference rather than waiting. Initialization requires IF clear and
may start once; ready methods deny access before initialization. Invalid maps
or capacity halt without publishing readiness or promising recoverable rollback.
Serial initialization diagnostics use owned copies outside the state borrow.
Allocation still zeroes before returning a grant; release retains identity/pin,
retirement and scrubbing obligations. No capacity, quota or ABI changed.

Four unsafe blocks were removed; the reviewed inventory now records **429 sites
across 101 sources**, with no new unsafe Send/Sync. The BSP/emergency exclusions
remain mandatory. This does not qualify SMP, complete memory/reference/device
retirement, worst-case masked duration or the wider F4/F5 audit. See
[memory access](MEMORY_ACCESS.md) for caller and failure obligations.

- **324 workspace unit tests**, **two compile-fail doctests**, **130 Python tests**
  and strict kernel host/normal/validation target lint passed. Logs remain at
  `build/memory-access-host-tests.log`, `build/memory-access-python-tests-expanded.log`
  and `build/memory-access-*-clippy.log`. The initial fixture self-test's
  formatting-sensitive preservation assertion failed; it remains separately at
  `build/memory-access-python-tests.log`. The corrected assertion matches the
  formatted allocation call, and the insertion anchor specifically excludes the
  hygiene probe before any live fixture ran. No VM failure was relabeled.
- Pinned strict-provenance Miri passed all **78 selected tests**, and native
  allocator stress passed, on clean `fb86009`. Source/archive, toolchain, commands
  and per-module hashes remain at
  `build/pure-rust-evidence/1791671903010068000/manifest.json`. This interprets the
  reused slot and pure allocator/ledger modules; the privileged adapter/physical
  operations are outside Miri scope. The unchanged bounded ownership-model lane
  was not rerun.
- The complete system suite passed all **eighteen** manifests on clean `fb86009`:
  storage creation/restore/read-only/recovery/failure, serial, network/no-HTTP,
  external SDK, memory preflight/ten allocation cutoffs, six actual protection
  probes and normal debug/release process/file workflows. Source remained
  unchanged throughout the campaign. Paths/hashes are indexed in
  `build/fb86009-system-evidence-index.json`; combined output remains in
  `build/memory-access-system-tests.log`.

Four independent live fixtures passed on clean `fb86009`, each retaining its
manifest under `build/memory-access-evidence/1791671903010051000/`: `before-init`,
`init-repeat`, `reentrant` and `irq-deferred`. The first three require their
distinct production software refusals and no continuation, CPU fault, reset,
stopped VM or exit. The allocation case holds the real state borrow after a grant
is allocated and before production zeroing. QMP sends one real keyboard event;
the guest requires a pending byte, unchanged IRQ count and empty queue until a
serial handshake releases the window. After borrow/publication retirement and
IF restoration, the actual handler delivers exactly one `a`. The returned grant
is live and completely zeroed; poisoning/release scrubs it and restores the frame
baseline. Nested masked memory observations/release preserve IF clear, and the
outer caller retains enabled IF. It covers one delayed allocation/keyboard
schedule, not exhaustive IRQ nesting, physical devices or DMA retirement.

The additional `init-if-enabled` fixture passed on clean
`1cfabc1ec1b40e962636d74c9eeb069ce61d7350`, at
`build/memory-access-evidence/1791672243316747000/init-if-enabled/manifest.json`.
Calling initialization after real IRQ enable requires the context refusal, not
the already-initialized reason. No Rust source changed after `fb86009`.
The shared paused-start/raw-QMP runner gained explicit serial contracts while
retaining its default checks. Both original defaults passed again on clean
`fb86009`: input delivery at
`build/input-irq-evidence/1791671954839429000/manifest.json` and root-observation
refusal at `build/cpu-paging-evidence/1791671954839313000/manifest.json`.

Five independent memory jobs raise the versioned contract and main branch
protection to **69 required app-bound checks**. All other fields were preserved,
with only the order-insensitive context/check arrays compared canonically.
Before/request/response/fresh-after records and hashes remain at
`build/ci-policy-evidence/memory-access-policy-1791672302127687000/`.

The prior published head `3733bbaeebe6877da88f5db86ca56aaf1b228b0a` completed all
**64 then-required checks: 60 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38091711830) passed every
job, including the complete remote system suite. Input IRQ, root-observation,
scoped-borrow and fresh-volume failure passed in
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38091711861).
Strict initial-RIP/NMI-IRET and
[user/kernel #XM](https://github.com/ErzenXz/GenOS/actions/runs/38091711840)
still failed. Artifacts remain under `build/remote-evidence/3733bba/`.
Its exact-head policy/execution audit at
`build/ci-policy-evidence/3733bba-final-audit/` uses the historical 64-check
contract and does not certify green verification. Required-success replay fails
at `build/ci-policy-evidence/3733bba-required-success/`. Both audits predate the
69-check update; the memory change's remote execution must be evaluated separately.

Local QEMU 11.1.2/retained firmware identity remains portability evidence against
the unchanged frozen 11.1.1 profile. No strict CPU requirement was relaxed, and
the remote ATA timeout remains unresolved. Complete ownership/decomposition,
interrupt timing, CPU/reference qualification, independent review and later
roadmap work remain open: **51/100**, Experimental, with PR #9 draft/unmerged.

## October 11 scoped network and storage coordinators

`323ae1d607fe03a6fc674fce4b8b1a9133688c13` replaces raw global protocol access
with an owned `ScopedCell<NetworkStack>` and groups storage scratch space, ATA
port authority and mount phase behind another scoped cell. All global network
reads/mutations and production storage mount/commit paths use higher-ranked
callbacks. ATA PIO helpers receive the borrowed port pair explicitly. The one
new unsafe Sync implementation requires Send values, protects its single value
dereference with acquire/release exclusion, and rejects contenders before value
access. It does not wait, poison, roll back or alter caller IF. Host unwinding
retires the borrow while retaining prior mutations. Seven host/Miri cases and
two new compile-fail checks exercise that contract. The safety rationale and
hardware caller obligations are in [coordinator access](COORDINATOR_ACCESS.md).

Network initialization and storage mount may start once per boot; unsuccessful
discovery consumes that attempt too. Reentry and repeated initialization/mount
halt with distinct production refusal records before another access or I/O.
Network IRQ readiness publication remains available during scopes, and bounded
storage PIO preserves caller IF. One BSP, synchronous coordination, no ordinary
IRQ borrowing of these states and fatal emergency isolation remain mandatory.
The scoped cell does not establish device/DMA retirement or hardware SMP safety.
ABI, image budgets, protocol/storage behavior and frozen reference remain unchanged.
The reviewed lexical inventory records **401 sites across 102 sources**: 29 fewer
unsafe blocks and one additional unsafe impl, for a net reduction of 28 sites.
This scoped review does not close the full F4 unsafe-boundary audit.

- **331 workspace unit tests**, **four compile-fail doctests**, **135 Python tests**
  and strict kernel host/normal/validation target lint passed. Logs remain at
  `build/coordinator-cell-host-tests.log`, `build/coordinator-cell-python-final.log`
  and `build/coordinator-cell-*-clippy.log`.
- Four independent live software fixtures passed on clean `323ae1d`, under
  `build/coordinator-access-evidence/1791673212136649000/`: `network-borrow`,
  `network-repeat`, `storage-borrow` and `storage-repeat`. Each preserves the
  production cell, adapter and fatal reporter and requires exact refusal ordering,
  no continuation/fault, pre-start QMP subscription and a live final VM status.
  These do not inject CPU or device faults. No NIC/data disk is required for the
  unavailable-discovery and ownership-only tests. Archive/fixture/image/log/QMP
  hashes and exact environment remain in individual manifests.
- The production fresh-volume write-failure regression passed on clean `323ae1d`
  at `build/storage-startup-evidence/1791673212136727000/manifest.json`. It exercises
  the new storage scratch/port scope through original quarantine and shell
  behavior; the fixture anchor follows the explicitly passed ATA port authority.
- Pinned strict-provenance Miri passed **85 selected tests**, including all seven
  new scoped-cell cases, and native allocator stress passed on clean `323ae1d`.
  Complete source/archive/toolchain identity, commands, deadlines and per-module
  logs/hashes remain at
  `build/pure-rust-evidence/1791673212136592000/manifest.json`.
  One fixed-seed interpreted execution is not exhaustive concurrency exploration;
  privileged CPU/device behavior remains outside Miri. The unchanged bounded
  ownership-model lane was not rerun.

The complete system suite passed all **eighteen** manifests on clean `323ae1d`:
storage creation/restore/read-only/recovery/failure, serial, network/no-HTTP,
external SDK, memory preflight/ten allocation cutoffs, six actual protection
probes and normal debug/release process/file workflows. Source remained unchanged
throughout the campaign. Paths/hashes are indexed in
`build/323ae1d-system-evidence-index.json`; combined output remains at
`build/coordinator-cell-system-tests.log`. A final local evidence check verified
the source/status and retained hashes for these manifests, the four coordinator
cases, fresh-volume regression and interpreted module logs.

Four independently scheduled coordinator jobs raise the versioned contract and
main protection to **73 required GitHub Actions app-bound checks**. Fresh readback
verifies that all other fields remain unchanged, comparing only the context/check
array ordering canonically. Before/request/response/after records and hashes remain
at `build/ci-policy-evidence/coordinator-access-policy-1791673224430611000/`.

The previous published head `bec495983ab626ed4f503ce55ecbea0201fbcac4` completed
all **69 then-required checks: 65 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38092684786) passed every
job, including the complete remote system suite. All five memory phase/borrow/
allocation-IRQ jobs and the production storage-create-failure regression passed
in [foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38092684783).
Strict initial-RIP/NMI-IRET and
[user/kernel #XM](https://github.com/ErzenXz/GenOS/actions/runs/38092684860)
still failed. Retained artifacts remain under `build/remote-evidence/bec4959/`,
with paths/hashes indexed in `evidence-index.json`. The historical exact-head
policy/execution audit at `build/ci-policy-evidence/bec4959-final-audit/` records
those 69 executed checks and does not certify green verification. Required-success
replay fails at `build/ci-policy-evidence/bec4959-required-success/`. Both predate
the 73-check upgrade; the new coordinator head needs separate remote execution.

Local QEMU 11.1.2 and retained firmware identity remain portability evidence
against the unchanged frozen 11.1.1 profile. The four strict CPU requirements
remain enforced; the remote ATA timeout's underlying cause remains unresolved.
Complete ownership/decomposition, IRQ timing and nesting, CPU/reference
qualification, independent review, sustained workloads and later roadmap work
remain open. Roadmap stays **51/100**, Experimental; PR #9 remains draft/unmerged.

## October 11 persistent VFS transaction ownership

`ac22cd8fd3b256083e47757164a0aa3e61136e16` replaces the runtime's raw rollback
copies with a permanent owned `VfsSnapshot` in the existing `ScopedCell`.
One borrow covers capture, RAM mutation, commit, any restore and failure-status
publication. All five mutation paths use `mutate_vfs`; no separately callable raw
capture/restore functions remain. Higher-ranked callbacks cannot return either
view; safe array/metadata copies replace two unsafe blocks. Mutation errors restore
the prior view and skip storage. Storage failures still restore before publishing
quarantine status, with no later runtime restore to erase it. No heap allocation,
ABI, VFS limits, media format or device semantics changed. See
[VFS transactions](VFS_TRANSACTIONS.md) for caller, ordering and failure obligations.

The reviewed lexical inventory records **399 sites across 103 sources**, with
no new unsafe construct or Send/Sync implementation. The permanent buffer avoids
another full VFS field in each runtime owner. IRQs remain available; ordinary IRQ
handlers do not access the rollback state, and emergency Rust reentry remains
forbidden. Wider ownership, lock order, DMA, SMP and latency qualification remain
open in F4/F5.

- **336 workspace unit tests**, **five compile-fail doctests**, **135 Python tests**
  and strict kernel host/normal/validation target lint passed. Logs remain at
  `build/vfs-rollback-host-final.log`, `build/vfs-rollback-python-tests.log`,
  `build/vfs-rollback-host-clippy-final.log`, `build/vfs-rollback-target-clippy.log`
  and `build/vfs-rollback-validation-clippy.log`.
- Five pure snapshot tests cover capture/mutation order, complete full-capacity
  restore, latest acknowledged state, independent owners and post-restore status.
  The existing production storage fault matrix now routes all **176** before/after
  write/flush failures through the actual snapshot and safe restore callback,
  retaining prior RAM/media/quarantine/no-I/O assertions and adding exact
  not-published/unknown status checks. This is the existing bounded simulated disk
  matrix, not physical-device fault qualification.
- The live `vfs-borrow` software fixture passed on clean `ac22cd8`, at
  `build/coordinator-access-evidence/1791673824237696000/vfs-borrow/manifest.json`.
  It holds a real snapshot callback while reentering the production rollback
  adapter and requires `VFS_TRANSACTION_REJECTED policy=halt` without continuation,
  fault, reset, VM exit or stopped status. The original paused-start/raw-QMP runner
  and exact serial contract are reused. It does not inject a CPU or device fault.
- Pinned strict-provenance Miri passed all **90 selected tests**, including the
  five new snapshot cases, and native allocator stress passed on clean `ac22cd8`.
  Complete source/archive/toolchain, commands, deadlines and module log hashes
  remain at `build/pure-rust-evidence/1791673824237644000/manifest.json`.
  Privileged CPU/device operations remain outside the interpreter scope; one
  fixed seed is not exhaustive concurrency exploration. The unchanged bounded
  ownership-model lane was not rerun.
- The complete system suite passed all **eighteen** manifests on clean `ac22cd8`:
  storage creation/restore/read-only/recovery/failure, serial, network/no-HTTP,
  external SDK, memory preflight/ten allocation cutoffs, six actual protection
  probes and normal debug/release process/file workflows. Source remained clean
  and unchanged throughout. Paths/hashes are indexed in
  `build/ac22cd8-system-evidence-index.json`; output remains at
  `build/vfs-rollback-system-tests.log`. A final check verified source/status and
  hashes for these manifests, the live VFS fixture and all interpreted logs.

The independent VFS transaction lane raises the versioned contract and main
protection to **74 required GitHub Actions app-bound checks**. Fresh readback
compares every other field exactly, normalizing only context/check array order.
Before/request/response/after records and hashes remain at
`build/ci-policy-evidence/vfs-rollback-policy-1791674128862651000/`.

The previous published head `3f6ba38dfc381aaebe8c3a29e934f6836fcad3f7` completed
all **73 then-required checks: 69 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38093785138) passed every
job, including the complete remote system suite. All four coordinator refusal
jobs and the production storage-create-failure regression passed in
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38093785145).
Strict initial-RIP/NMI-IRET and
[user/kernel #XM](https://github.com/ErzenXz/GenOS/actions/runs/38093785153)
still failed. Retained artifacts remain under `build/remote-evidence/3f6ba38/`,
with paths/hashes indexed in `evidence-index.json`. The historical exact-head
policy/execution audit at `build/ci-policy-evidence/3f6ba38-final-audit/` records
73 completed checks and does not certify green verification. Required-success
replay fails at `build/ci-policy-evidence/3f6ba38-required-success/`. Both predate
the 74-check upgrade; the VFS change needs separate remote execution.

Local QEMU 11.1.2 and retained firmware identity remain portability evidence
against the unchanged frozen 11.1.1 profile. The four strict CPU requirements
remain enforced, and the remote ATA timeout's underlying cause is unresolved.
Complete ownership/decomposition, IRQ timing/nesting, CPU/reference qualification,
independent review, sustained workloads and later roadmap work remain open.
Roadmap stays **51/100**, Experimental; PR #9 remains draft/unmerged.

## October 11 dormant framebuffer ownership and raw mapping boundary

`33810c08dcb43997afa9b7061481bda2d9c2a396` includes the framebuffer ownership
change from `c121a598706ac0c60cc5890f98446b482b844803` and its raster correction.
The implementation removes the dormant renderer's safe
arbitrary-address constructor and shared mutable global backbuffer. A safe
RAM-backed constructor now borrows exclusive caller-owned target/backbuffer
slices. The separate unsafe MMIO constructor records mapping, alignment,
non-trapping stores, external-memory/device exclusivity and lifetime obligations;
there is currently no production caller. Numeric admission rejects invalid
layout, format, extent, alignment, short buffers and overlapping backbuffer
ranges before constructing a device. No Rust MMIO reference is fabricated.
DisplayManager now carries the borrowed storage lifetime, and renderer/recovery
functions borrow that typed owner. The serial composition root still creates no
framebuffer; its source guard now rejects all direct FramebufferDevice calls.
ABI, limits and media/reference contracts are unchanged.

Raster entry uses wide clipping/index arithmetic for extreme rectangles,
blits, lines and circles; RAM and MMIO writes have distinct bounds/provenance
obligations. RGB/BGR packing retains the zero reserved byte, and presentation
preserves padding/tail storage. The reviewed inventory now records **398 sites
across 103 sources**, one fewer unsafe block. Three framebuffer unsafe constructs
have explicit obligations in [the ownership review](FRAMEBUFFER_OWNERSHIP.md).
No unsafe Send/Sync implementation was added; the device is neither Send nor
Sync. This is a scoped safety/interface fix, not graphical hardware qualification
or completion of F4/F5/Stage 9.

- **347 workspace unit tests**, **nine compile-fail doctests**, **135 Python tests**
  and strict kernel host/normal/validation lint passed. Logs remain at
  `build/framebuffer-phase-host-tests.log`,
  `build/framebuffer-phase-python-tests.log` and
  `build/framebuffer-phase-*-clippy.log`. Extracting the numeric alias helper
  initially left a double dereference after changing its parameter to a slice;
  the compiler rejected it. Those failed compiler/Python-wiring runs remain at
  `build/framebuffer-alias-extraction-*.log`; the corrected helper uses the slice
  directly and the final checks above passed. No failed VM/Miri run was relabeled.
- Eleven new tests cover rejected dimensions/formats/extents/buffers, numeric MMIO
  range/overlap admission without access, RGB/BGR packing, buffered present and
  overlay restore, extreme geometry/blits/lines/circles, padding/tail canaries,
  independent surfaces and small-surface wallpaper/checker/stroke/overlay work.
  Four new compile-fail cases reject buffer aliasing, escaping owner lifetimes,
  safe MMIO construction and thread transfer.
  The eleventh compares all 4,096 ordered endpoint pairs in a bounded grid
  against an independent iterative Bresenham oracle and checks padding canaries.
- The initial clipping implementation passed its 100 selected Miri tests and
  all 18 system workflows on clean `c121a59`, but a subsequent semantic oracle
  found that clipping endpoints changed raster phase: the line from (-2,-2) to
  (0,2) lost pixel (0,1). This was a visible-output error, not a Miri finding.
  The counterexample remains at `build/framebuffer-line-phase-counterexample.log`;
  initial evidence remains at
  `build/pure-rust-evidence/1791674880213158000/manifest.json` and
  `build/c121a59-system-evidence-index.json`. The corrected path derives the
  original Bresenham phase with wide arithmetic and skips invisible major-axis
  steps. The retained oracle and extreme/even-width brush tests pass.
- Pinned `nightly-2026-09-21` Miri with strict provenance and seed 1 passed
  **101 production-selected tests** on clean `33810c0`, plus the unchanged native
  20,000-operation allocator stress. Manifest, per-module logs and hashes remain
  at `build/pure-rust-evidence/1791675362050061000/`. This includes all eleven
  framebuffer tests on borrowed RAM and numeric MMIO admission without touching
  device memory. Miri does not execute real MMIO, IRQ, DMA or page-table hardware.
- The complete `cargo xtask test` suite passed **18 clean-source system workflows**
  on `33810c0`: storage creation/restore/read-only/recovery/failure, serial input,
  network/no-HTTP, external SDK, memory preflight/ten allocation cutoffs, six
  actual protection probes and normal debug/release process/file workflows.
  Paths/hashes are indexed in `build/33810c0-system-evidence-index.json`; output
  remains at `build/framebuffer-phase-system-tests.log`. A final check verified
  source/status and hashes for all manifests and interpreted/native logs before
  this documentation update. Local QEMU 11.1.2 remains portability evidence
  against the unchanged frozen 11.1.1 profile.

The prior published head `a77406d693ce86de8753d24f5d14d5e1a7e573a8` completed
all **74 required checks: 70 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38094451756) passed the
complete remote system suite. All five coordinator refusal jobs, including VFS
transaction reentry, and production storage-create-failure passed in
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38094451762).
Strict initial-RIP/NMI-IRET and
[user/kernel #XM](https://github.com/ErzenXz/GenOS/actions/runs/38094451842)
still failed. Artifacts remain under `build/remote-evidence/a77406d/`, with
29 retained manifests (including workflow duplication), paths and hashes indexed
in `evidence-index.json`. The exact-head policy/execution audit at
`build/ci-policy-evidence/a77406d-final-audit/` passed its 74-check contract audit
and explicitly records failed verification. Required-success replay fails at
`build/ci-policy-evidence/a77406d-required-success/`. Main protection remains
unchanged at 74 strict app-bound checks; no CPU requirement was removed or relaxed.
The new framebuffer head requires its own remote execution.

Complete ownership/decomposition, IRQ timing/nesting, CPU/reference qualification,
independent review, sustained workloads, actual graphics and later platform work
remain open. The underlying remote ATA timeout remains unresolved. Roadmap stays
**51/100**, Experimental; PR #9 remains draft/unmerged.

## October 11 VirtIO TX timeout and completion ownership

`899624252d3269e0af0a0d99d42f7c5187297c59` fixes reuse of the single permanent
TX DMA buffer after an uncertain publication. The old driver returned false on
its polling deadline, then let the next send rewrite the same buffer/descriptor
without observing completion. It also accepted any changed used index. A new
production `TxQueue` tracks one in-flight descriptor, requires exactly one
wrapping used-index advance with ID zero, and makes timeout/malformed completion
quarantine irreversible for that instance. Reservation precedes every TX buffer
write. Further TX/RX calls return before mutation or notification; even a late
valid completion cannot authorize reuse. Rejected completions leave the owned
used counter and successful-TX metrics unchanged. Healthy queue layout, capacity,
interrupt/coordinator ordering, ABI, limits and frozen reference remain unchanged.

The permanent buffers stay reserved: quarantine does not stop DMA, establish
reset completion, scrub/free memory or authorize another initialization. No
recovery/reset path is added. The [ownership review](TX_QUEUE_OWNERSHIP.md) records
caller obligations and remaining raw-DMA, RX, mapping, reset and isolation work.
This scoped fix does not close F3.2/F4/F6.4/H-DMA or qualify physical devices.

- An archived-source host fixture reproduces the old overwrite on published
  `719757d7763d373367e45719682950dbb0e1d358`: after two real production polling
  timeouts the first packet byte changes from 0x45 to 0x99. The failing assertion,
  exact patch, command, source/archive identity and hashes remain at
  `build/tx-timeout-counterexample/`. Notification targets borrowed RAM and no
  device DMA runs in this host counterexample; it is not a hardware fault claim.
- **353 workspace unit tests**, **nine compile-fail doctests**, **135 Python tests**
  and strict host/normal/validation kernel lint passed. Logs remain at
  `build/tx-ownership-host-tests.log`, `build/tx-ownership-python-tests.log` and
  `build/tx-ownership-*-clippy.log`. The reviewed inventory records **400 lexical
  sites across 104 sources**: two added unsafe blocks are in the existing
  exclusive host DMA fixture; no production unsafe block or unsafe Send/Sync
  implementation was added. Initial inventory-drift checks failed as expected
  until explicit source/context review and baseline replacement.
- Six new pure tests cover success, busy reservation, timeout/late completion,
  bad descriptor IDs, stale/skipped/excess used indices, unsolicited/duplicate
  completion and wrap. The existing single driver fixture retains its coalesced
  RX/wrap/invalid-advance checks and now executes production TX success, bad ID,
  excess advance and the real polling timeout. After each rejected completion it
  injects a plausible late completion and checks denied send/receive, unchanged
  buffer bytes, descriptor fields, available index and notification count.
- Pinned `nightly-2026-09-21` Miri with strict provenance and seed 1 passed
  **107 selected tests**, including all six new TX-state tests, plus the unchanged
  native 20,000-operation allocator stress, on clean `8996242`. Manifest,
  per-module logs and hashes remain under
  `build/pure-rust-evidence/1791675963142701000/`. Real DMA, MMIO/PIO, interrupts
  and CPU/page-table semantics remain outside interpreter execution.
- The complete `cargo xtask test` suite passed **18 clean-source system workflows**
  on `8996242`, including both real modern VirtIO network/no-HTTP workflows,
  storage creation/restore/read-only/recovery/failure, serial input, external SDK,
  memory preflight/ten allocation cutoffs, six actual CPU protection probes and
  normal debug/release process/file workflows. Paths/hashes remain in
  `build/8996242-system-evidence-index.json`, with output at
  `build/tx-ownership-system-tests.log`. Final qualification checked clean source,
  manifest status/identity and interpreted-log hashes before this ledger update.
  Healthy transport evidence does not inject a real device timeout or prove DMA
  quiescence. Local QEMU 11.1.2 remains portability evidence against frozen 11.1.1.

The previous framebuffer head `719757d7763d373367e45719682950dbb0e1d358`
completed all **74 required checks: 70 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38095871073) passed the
complete remote system suite. All five coordinator refusal cases and production
storage-create-failure passed in
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38095871096).
Strict initial-RIP/NMI-IRET and
[user/kernel #XM](https://github.com/ErzenXz/GenOS/actions/runs/38095871100)
still failed. Retained artifacts, paths and hashes remain at
`build/remote-evidence/719757d/`; its index covers 29 manifests with workflow
duplication, not 29 distinct required checks. The exact-head policy/execution
read at `build/ci-policy-evidence/719757d-final-audit/` passed its contract audit
while explicitly recording failed verification. Required-success replay fails
at `build/ci-policy-evidence/719757d-required-success/`. Main protection remains
unchanged at 74 strict app-bound checks; all four CPU requirements stay enforced.
The new TX head requires its own remote execution.

Roadmap stays **51/100**, Experimental; PR #9 remains draft/unmerged. Broader
ownership, IRQ latency/nesting, CPU/reference qualification, independent review,
sustained workloads and later platform/application work remain open. The
underlying remote ATA timeout remains unresolved.

## October 11 immutable VirtIO RX completion batches

`a986189a89da67849f670db0866ef945da905411` moves RX used-counter/batch ownership
into the production `RxBatch<8>`. Before copying any packet or reposting any
buffer, the driver captures and validates the whole bounded used-ring prefix:
exact wrapping advance/count, every descriptor ID, uniqueness within that
snapshot and every raw DMA extent. It applies acquire ordering after observing
the device's used index and keeps the admitted records immutable while draining.
New interrupt readiness remains pending for the next snapshot. Later snapshots
may legitimately complete a descriptor that the coordinator copied/reposted
from an earlier batch. Packet lengths above the unchanged 1518-byte frame budget
but inside the valid DMA buffer retain the existing drop/repost policy.

Duplicate, invalid-ID or invalid-extent batches quarantine before the first
copy/repost, leave the caller's packet and owned used counter unchanged, and
publish no success or notification. Later RX/TX entry remains denied even after
a plausible late record. Quarantine does not establish reset/quiescence or free,
scrub or reconstruct DMA storage. The [RX ownership review](RX_QUEUE_OWNERSHIP.md)
records caller obligations, coherent/trusted-device assumptions and remaining
raw-DMA, claim/initialization, mapping/reset/isolation work. ABI, permanent DMA
capacity, network frame budget and the frozen reference remain unchanged; this
does not close F3.2/F4/F6.4/H-DMA or qualify malicious/physical devices.

- An archived-source counterexample on prior published
  `6d149ad73b6602d3f935744dd40e641687777ee7` captures two used entries with the
  same descriptor ID. The old production driver accepts the first packet and
  advances available.index from eight to nine, returning that buffer before
  validating the duplicate. The failing assertion, patch, source/archive
  identity, command and hashes remain at `build/rx-duplicate-counterexample/`.
  Notifications target borrowed RAM; no hardware DMA runs in that host fixture.
- **360 workspace unit tests**, **nine compile-fail doctests**, **135 Python tests**
  and strict kernel host/normal/validation lint passed. Logs remain at
  `build/rx-batch-final-host-tests.log`, `build/rx-batch-final-python-tests.log`
  and `build/rx-batch-final-*-clippy.log`. The seven new pure tests cover ordered
  drain, all 28 duplicate-position pairs in a full batch, malformed extents/IDs
  after a valid prefix, stale/excess/incomplete snapshots, pending-batch
  replacement, legitimate later reuse, empty/wrapping indices, quarantine and
  separate packet-size admission. Existing TX regressions remain intact.
- Follow-up `c6757356a10cbfc65f0b941b1f84652b031415f0` keeps the original
  one-interrupt/two-packet coalescing check separate from the new arrival/IRQ
  during a pending batch. Its complete **360 unit/nine compile-fail** run passed
  at `build/rx-batch-isolated-host-tests.log`. The diff changes only the driver's
  `cfg(test)` fixture and its inventory. The production prefix is byte-identical
  to `a986189`; all other sources and Miri selections are unchanged. Exact
  correspondence and the host-log hash remain at
  `build/rx-batch-production-correspondence.json`. The reviewed inventory now
  records **404 lexical sites across 105 sources**, four added host-fixture
  unsafe blocks across these commits and no added production unsafe block or
  unsafe Send/Sync implementation. Inventory-drift checks failed as expected
  before explicit source/context review and baseline replacement.
- Pinned `nightly-2026-09-21` strict-provenance Miri with seed 1 passed **114
  selected tests**, including all seven RX-state tests, plus the unchanged native
  20,000-operation allocator stress, on clean `a986189`. Manifest, per-module
  logs and hashes remain at `build/pure-rust-evidence/1791676687144625000/`.
  Actual DMA, MMIO/PIO, interrupt and CPU/page-table semantics remain excluded.
- The complete `cargo xtask test` suite passed **18 clean-source workflows** on
  `a986189`, including modern VirtIO network/no-HTTP, storage
  creation/restore/read-only/recovery/failure, serial input, external SDK,
  memory preflight/ten allocation cutoffs, six CPU protection probes and normal
  debug/release process/file workflows. Paths/hashes are indexed at
  `build/a986189-system-evidence-index.json`; output remains at
  `build/rx-batch-system-tests.log`. Final checks verified clean source,
  manifest/log identity and hashes, the archived counterexample and the host-only
  follow-up correspondence before this documentation update. Healthy transport
  tests do not inject a real malformed device batch or establish DMA isolation.
  Local QEMU 11.1.2 remains portability evidence against frozen 11.1.1.

The previous TX head `6d149ad73b6602d3f935744dd40e641687777ee7` completed all
**74 required checks: 70 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38096425211) passed the
complete remote system suite. All five coordinator refusal cases and production
storage-create-failure passed in
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38096425216).
Strict initial-RIP/NMI-IRET and
[user/kernel #XM](https://github.com/ErzenXz/GenOS/actions/runs/38096425274)
still failed. Retained artifacts and indexed paths/hashes remain at
`build/remote-evidence/6d149ad/`; 29 manifests include workflow duplication rather
than 29 distinct required checks. The exact-head policy/execution read at
`build/ci-policy-evidence/6d149ad-final-audit/` passed its contract audit while
explicitly recording failed verification. Required-success replay fails at
`build/ci-policy-evidence/6d149ad-required-success/`. Main protection remains
unchanged at 74 strict app-bound checks; all four CPU requirements stay enforced.
The new RX head requires its own remote execution.

Roadmap stays **51/100**, Experimental; PR #9 remains draft/unmerged. Broader
ownership, IRQ latency/nesting, CPU/reference qualification, independent review,
sustained workloads and later platform/application work remain open. The
underlying remote ATA timeout remains unresolved.

## October 11 permanent VirtIO allocation claim

`321813eaecb83442325b3cde22cf54c8245592b1` replaces four raw mutable DMA globals
with one static `PermanentDma<VirtioDmaMemory>`. Discovery claims before any
PCI/PIO/MMIO access and moves its unique token into the driver. Failed or absent
device initialization, fallback, drop and unwind never release that claim.
Repeated discovery or owner initialization halts before hardware I/O with
`NETWORK_DEVICE_INIT_REJECTED policy=halt`. Existing reset-before-queue-clear,
TX quarantine and immutable RX batch policies remain intact. The allocation
payload remains 28,672 bytes; the aligned wrapper reserves 32,768 bytes, adding
one 4096-byte metadata/alignment page. ABI 18, frame/descriptor budgets and the
frozen reference remain unchanged. [Caller obligations](PERMANENT_DMA.md) retain
mapping/coherence, device directions, completion/reset, removal, isolation and
SMP as separate requirements; this is no claim of DMA quiescence or release.

- The archived old driver on `d203b4322a1d7a5440eff89aa6e6c5c6972ca4f4` returns
  from a second direct discovery after its unavailable first attempt. The
  no-NIC live VM counterexample, source/archive/image identity, fixture patch,
  QMP transcript and hashes remain at `build/permanent-dma-old-counterexample/`.
  The new strict refusal validator rejects that old continuation.
- **366 workspace unit tests**, **13 compile-fail doctests**, **135 Python tests**
  and strict kernel host/normal/validation Clippy passed. The initial workspace
  run failed an obsolete source-wiring assertion for a removed raw global; the
  corrected assertion requires the permanent allocation and owned token. Both
  logs remain at `build/permanent-dma-host-tests.log` and
  `build/permanent-dma-host-tests-rerun.log`; Python/lint logs use the same prefix.
- Pinned `nightly-2026-09-21` Miri passed **120 selected tests** with strict
  provenance/seed 1, including six permanent-claim cases. The unchanged native
  20,000-operation allocator stress and bounded model also passed: **3,257,436
  sequences / 19,248,492 transitions**, with retained injected-oracle failure
  and safe production replay. Exact clean source/archive identity and per-command
  log hashes remain at `build/pure-rust-evidence/1791677804558770000/`.
  Four new compile-fail checks deny movable storage, token cloning/sharing and
  sharing a non-Send payload. One interpreted thread schedule is not exhaustive
  concurrency qualification, and no actual device DMA executes under Miri.
- All **six coordinator refusal VM cases** passed on clean `321813e` under
  `build/coordinator-access-evidence/1791677804558805000/`. The new
  `network-device-repeat` case deliberately calls `stack.device.discover()`
  under the ordinary coordinator borrow, independently of its outer init guard.
  It requires distinct refusal and live QMP status, rejecting continued dispatch,
  CPU faults, reset and stopped/exited guest substitutes. No NIC is attached.
- The complete `cargo xtask test` passed **18 clean-source workflows** on
  `321813e`, including healthy VirtIO/no-HTTP, production storage
  create/restore/read-only/recovery/failure, SDK, serial input, memory pressure
  and ten allocation cutoffs, six CPU protection probes and normal debug/release
  workflows. Manifest identities/hashes are indexed at
  `build/321813e-system-evidence-index.json`; output remains at
  `build/permanent-dma-system-tests.log`. The final audit at
  `build/permanent-dma-verification.json` checks the manifests, all pure-run log
  hashes, coordinator evidence, old counterexample and policy records. Local
  QEMU 11.1.2 remains portability evidence against frozen 11.1.1.
- Explicit source/context review records **409 lexical unsafe/assembly sites
  across 106 sources**. The delta is one production unsafe Sync implementation,
  bounded by Send and the irreversible private claim, plus four pure-test raw
  pointer blocks. No unsafe Send implementation was added. Existing driver raw
  accesses now derive from its token; mapping, bounds, ordering and actual
  CPU/device access obligations still apply. Inventory presence is no whole-kernel
  unsafe review or certification.

Previous published `d203b43` completed **74 required checks: 70 passed, four
failed**. [Main CI](https://github.com/ErzenXz/GenOS/actions/runs/38097246727)
passed; [foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38097246729)
and [exception entry](https://github.com/ErzenXz/GenOS/actions/runs/38097246760)
retain only the strict initial-RIP/NMI-IRET and user/kernel #XM failures.
All artifacts are retained at `build/remote-evidence/d203b43/`; its integrity audit
checked 92 manifests and 129 retained artifact hashes. Manifest duplication across
workflows is not a required-check count. The read-only audit at
`build/ci-policy-evidence/d203b43-final-audit/` uses that head's historical
74-check contract, records failed verification and retains required-success
rejection. Distribution QEMU/firmware remains portability evidence.

Main protection is now **75 strict app-bound checks**, adding only
`Foundation coordinator-network-device-repeat`. Fresh before/request/response/
after and contract hashes remain at
`build/ci-policy-evidence/permanent-dma-policy-1791677861428065000/`. Readback
compares every unrelated field exactly, normalizing only required-array ordering.
All four strict CPU checks remain enforced. The new published head requires
separate exact-head remote execution.

The original console checklist remains **51/100**, Experimental. PR #9 stays
draft/unmerged. Full roadmap work includes ownership, CPU/reference qualification,
independent review, sustained workloads and later platform/application stages;
this change closes none of their broader gates. The underlying remote ATA timeout
remains unresolved.

## October 11 single-boot lifecycle churn and syscall diagnostic overflow

Production source `2e537dcf57934744c25c60537107c8e04cbe813e` fixes a valid
syscall panicking after its diagnostic byte counter overflows. Ping, ABI, report
and output now use the pure `DiagnosticCounter`: 64-bit atomic event totals and
returned values saturate without wrapping. Initial boot validation still
requires exact totals, so extra calls are not hidden by saturation at a boot
threshold. No allocation/handle authority, ABI 18, capacity budget, CPU entry
policy or frozen reference changed. The four counters occupy 32 rather than
four bytes before surrounding linker alignment; no unsafe code was introduced.

The new [single-boot lifecycle workload](LIFECYCLE_QUALIFICATION.md) only adds a
probe call and function to an immutable source archive. All original process
construction, Ring 3 execution, syscall, context, scrub, handle cleanup and reap
functions remain unchanged. It alternates normal exit and output-observed
kill/reap, reuses one manager's slot with increasing incarnation, and requires
exact live-frame/slot/active baselines, cumulative reclamation, consistent
allocator/ledger state and restored IF after every cycle. The host parser also
requires ordered real production image-load, spawn, user output, terminal,
reclamation and reap records per cycle. The fixed VM budget is 1800 seconds,
separate from the 600-second build budget.

- The first full run on clean `19f53ad248e5ff9f10fc967b794250e16f71ba1a`
  completed 231 cycles and panicked at cycle 232, source line 6503, in the
  production `PING_COUNT.fetch_add(...) + 1`. No fault was injected. Raw logs,
  exact source/archive/image identity and hashes remain at
  `build/lifecycle-churn-evidence/1791678519435789000/`; the counterexample audit
  is `build/lifecycle-counterexample-audit.json`. The initial 20-cycle pass on
  that same source is explicitly exploratory, not a 10,000-cycle qualification.
- The first corrected-kernel 10,000-cycle run and 512-cycle counterpart both
  reached their final VM summaries, then failed host admission because the
  initial parser wrongly excluded PIDs 1–3. Production admits every nonzero
  byte PID. Both failed manifests remain unchanged under runs
  `1791678682128761000` and `1791679092228681000`; they are not relabeled as
  passes. The corrected harness checks the entire 1–255 succession and requires
  PID reuse only after 255 cycles. Fresh runs below provide passing admission.
- Clean harness source `9a9913a5dd657df90bd8d3d3063893b6df83b7f6` passed
  **10,000 cycles: 5,000 normal exits, 5,000 kills, 100,000 reclaimed process
  frames**, with all 255 PIDs reused and the live-frame baseline **1263** after
  every cycle. Source/fixture/image and raw serial/QEMU/QMP evidence remain at
  `build/lifecycle-churn-evidence/1791679263430032000/`. A separate **512-cycle**
  run on the same source passed at `build/lifecycle-churn-evidence/1791679263430055000/`,
  with 256 exits, 256 kills and 5120 reclaimed frames. It explicitly does not
  satisfy the 10,000-cycle count. These totals are cumulative page lifetimes,
  not simultaneous pressure or physical-remanence erasure guarantees.
- **369 workspace unit tests**, **13 compile-fail doctests**, **148 Python tests**
  and strict kernel host/normal/validation Clippy passed. Three new pure tests
  cross the former byte limit, verify u64 saturation and concurrent event totals.
  Logs use `build/lifecycle-counter-*-tests.log`,
  `build/lifecycle-counter-*-clippy.log` and
  `build/lifecycle-delivery-final-python-tests.log`. Inventory source/context
  review retains **409 lexical sites across 107 sources**, with no new unsafe
  block, unsafe Send/Sync or assembly operation.
- Pinned strict-provenance Miri/seed 1 passed **123 selected tests** plus the
  unchanged native allocator stress on clean `2e537dc`; the bounded model again
  passed 3,257,436 sequences and 19,248,492 transitions with its injected-oracle
  counterexample and safe replay. Exact per-command results/hashes remain at
  `build/pure-rust-evidence/1791678682128786000/`. The complete system suite also
  passed **18 clean-source workflows** on that core, including network/no-HTTP,
  storage failures/recovery, SDK, memory/ten allocation cutoffs, six protection
  probes and normal debug/release boots. Its manifest/log hashes are indexed at
  `build/2e537dc-system-evidence-index.json`; output remains at
  `build/lifecycle-counter-system-tests.log`.
- `tools/audit_lifecycle_churn.py` checks source/archive identity, the archived
  literal fixture template without executing archived Python, artifact hashes,
  every lifecycle record, raw QMP correspondence and live status. It rejects
  failed manifests and cannot admit a short run as 10,000 cycles. Replay results
  remain at `build/lifecycle-10000-replay.json` and
  `build/lifecycle-boundary-replay.json`. Final combined checks at
  `build/lifecycle-delivery-verification.json` also prove all compiled kernel,
  bootloader, userspace, ABI, compiler/configuration and Miri/model inputs remain
  unchanged from `2e537dc`; subsequent changes affect harness/audit/CI/docs only.

Previous published `226f8bb3e9bc4b89a00ed560c86dcb87432147f4` completed **75
required checks: 71 passed and four failed**. Its
[main CI](https://github.com/ErzenXz/GenOS/actions/runs/38098174888) passed;
[foundation containment](https://github.com/ErzenXz/GenOS/actions/runs/38098174866)
passed direct-device rediscovery refusal and retains only initial-RIP/NMI-IRET
failures; [exception entry](https://github.com/ErzenXz/GenOS/actions/runs/38098174903)
retains user/kernel #XM failures. All artifacts remain under
`build/remote-evidence/226f8bb/`; integrity checks cover 93 manifests and 137
artifact hashes, including workflow duplication. The early policy read correctly
failed while Build and boot was pending at `build/ci-policy-evidence/226f8bb-final-audit/`.
The completed 75-check audit is `build/ci-policy-evidence/226f8bb-completed-audit/`;
required-success rejection remains at `build/ci-policy-evidence/226f8bb-required-success/`.
Explicit historical-contract replay is retained separately; that option requires
both recorded responses and cannot override live enforcement.

Main now requires **76 strict app-bound checks**, adding only
`Foundation lifecycle-counter-boundary` with 512 cycles and a 180-second VM
budget. Every other policy field is preserved in
`build/ci-policy-evidence/lifecycle-counter-policy-1791679362567210000/`.
The weekly/manual long-validation workflow runs the full fixed 10,000-cycle
command and retains first-failure evidence. Configuration is not remote execution
of that long run, and the new published head needs its own 76-check execution.

F6.6 remains open: this serial one-child workload is a debug validation kernel
with optimized userspace and does not establish 24-hour mixed memory/IPC/I/O
pressure, sustained release behavior, concurrent-child/cancellation/device
schedules or C5's later 72-hour console workload. Local QEMU 11.1.2 remains
portability evidence against frozen 11.1.1. Full roadmap scope, the original
**51/100** console count, Experimental status and draft/unmerged PR #9 remain
unchanged; independent review and all four strict CPU failures stay open.


## October 11 interrupt startup admission and descriptor publication

The initializer formerly rewrote the live IDT and reprogrammed PIC/PIT on every
safe call. The new repeat-before-seal fixture on clean `9884f31` reproduced two
`IRQ_READY` lines and `INTERRUPT_ADMISSION_RETURNED`. Its original failed manifest,
archive/fixture/image identities and raw evidence remain at
`build/interrupt-admission-evidence/1791680141130631000/repeat-before-seal/`.
No injected exception or validator waiver turns that invalid continuation into
passing qualification.

Qualified core **`4f9f4f7d2c0f4a1b46c746eba0a765e2a3f1a48d`** fills all IDT vectors,
including IRQ/MSI-X/syscall overrides and syscall DPL, in the original guarded
architecture pass before LIDT. The later setters are removed. An irreversible BSP
phase gate publishes completed architecture setup, claims PIC/PIT setup once and
admits interrupt enablement only after controller readiness. Rejected calls clear
IF and halt before controller I/O or STI. Main still seals IDT/kernel mappings
before enabling IRQs. [The contract](INTERRUPT_ADMISSION.md) records remaining
unsafe/raw CPL0, TSS/emergency, hardware and SMP obligations.

- All **four new VM cases** passed on that clean source: setup before architecture,
  repeat before sealing, repeat after sealing with IRQs enabled, and enablement
  before controller setup. Evidence is at
  `build/interrupt-admission-evidence/1791680251579028000/`. Call-only fixtures
  preserve production checks/hardware code and require exact ordered refusal,
  no CPU exception or continued boot, and running QMP status after deliberate
  halt. Raw QMP/serial/build/command files and hashes remain retained.
- All **five original BSP fixtures** passed, including one/four-vCPU normal boot,
  repeated entry, repeated architecture initialization and injected non-BSP role.
  Evidence is at `build/bsp-evidence/1791680301554812000/`; the injected role case
  does not simulate an AP trampoline.
- **371 workspace unit tests**, **13 compile-fail doctests**, **154 Python tests**
  and strict kernel host/normal/validation Clippy passed. Logs use
  `build/interrupt-phase-workspace-tests.log`, `build/interrupt-phase-python-tests.log`
  and `build/interrupt-phase-*-clippy.log`. The inventory now records **405 lexical
  sites across 107 sources**, removing four lexical unsafe-function sites from
  the two setters and their unsafe pointer signatures. No new unsafe block,
  unsafe Send/Sync or assembly is added; the complete caller audit remains open.
- Pinned strict-provenance Miri/seed 1 passed **131 selected tests**, adding all
  eight boot/table/controller identity, ordering/readiness and competing-claim
  tests. Native 20,000-operation allocator stress and the bounded model's
  3,257,436 sequences / 19,248,492 transitions passed again, including retained
  injected-oracle and safe replay records. Exact commands/results/log hashes
  remain at `build/pure-rust-evidence/1791680252680995000/`.
- The full suite passed **18 system workflows** on this clean core, including
  network/no-HTTP, storage creation/restore/read-only/failure/recovery, SDK,
  serial input, memory/ten allocation cutoffs, six CPU protection probes, and
  normal debug/release boots with real process/file I/O. The manifest index is
  `build/4f9f4f7-system-evidence-index.json`; the command log is
  `build/interrupt-phase-system-tests.log`.
- A fresh **512-cycle** Ring 3 run passed on the new core with 256 exits, 256 kills,
  5120 reclaimed frames, all 255 nonzero PIDs and exact baseline 1263 after
  every cycle. Evidence is at `build/lifecycle-churn-evidence/1791680372534999000/`;
  archived-source/fixture/raw-QMP replay passed at
  `build/interrupt-phase-lifecycle-replay.json`. This short run explicitly does
  not qualify 10,000 cycles. The earlier full-count result retains its earlier
  core/harness identity and is not reattributed to this changed architecture.

Combined source/archive, fixture reconstruction, serial/QMP, manifest/log and
policy checks remain at `build/interrupt-delivery-verification.json`. The core
was committed clean before execution. Subsequent publication changes are Markdown
only; correspondence records that fact instead of claiming tests executed on a
later documentation SHA. These self-consistency checks are not signed attestation
or independent review.

Previous published **`ae586e1d53cd6016253546e97a7097347c402eb6`** completed **76
required checks: 72 passed and four failed**. [Main CI](https://github.com/ErzenXz/GenOS/actions/runs/38099810766)
passed; [Foundation](https://github.com/ErzenXz/GenOS/actions/runs/38099810756)
passed the new 512-cycle regression and retains initial-RIP/NMI-IRET failures; [Exception entry](https://github.com/ErzenXz/GenOS/actions/runs/38099810773)
retains user/kernel #XM failures. All workflow artifacts remain under
`build/remote-evidence/ae586e1/`; integrity checks cover **94 manifests and 145
artifact hashes**, including duplication. The completed 76-check reporting audit
is `build/ci-policy-evidence/ae586e1-completed-audit/`, with verification false;
explicit retained-contract required-success rejection is preserved separately at
`build/ci-policy-evidence/ae586e1-required-success/`.

Main now requires **80 strict app-bound checks**, adding only the four
`Foundation interrupt-*` cases. Readback preserves every unrelated protection
field in `build/ci-policy-evidence/interrupt-admission-policy-1791680279140833000/`.
The next published head needs its own complete 80-check execution; configuration
and policy updates do not establish remote success. No failing CPU lane is removed
or relaxed. Local QEMU 11.1.2 remains portability evidence against frozen 11.1.1.
Full roadmap scope, the original **51/100** console count, Experimental status and
draft/unmerged PR #9 remain unchanged. Wider ownership/IRQ review, 24-hour mixed
pressure, frozen-reference qualification and independent review remain open.

## October 13 host coverage feedback slice

The interrupted F6.2 harness work was completed locally on a dirty checkout
based on `ef2bc6812e53747733536c874a9f13ade66ae9ac`. The host-only
[`coverage-fuzz` lane](../tools/coverage-fuzz/README.md) verifies every source
file against the LLVM 21.1.8 commit and SHA-256 lock, builds its own libFuzzer
runtime, instruments the Rust target and production-linked parser code with
SanitizerCoverage, and retains per-target corpora, logs, summaries and crash
artifacts under `build/coverage-fuzz/`.

Ten targets each completed 5,000 cases without a crash: ELF, native ELF, IPv4,
IPv6, UDP, TCP, sockets, boot maps, paths and RX/TX descriptors. Final edge
coverage ranged from 12 to 210; the socket target reported 797 features.
The retained logs show coverage-selected corpus growth on multiple targets;
the TCP target added none after its earlier run had already found four. These are
libFuzzer counters for this host build, not whole-kernel coverage or a stability
claim. `cargo test --workspace --offline --locked`, the parser-stress CLI tests,
strict parser-stress Clippy, formatting and Markdown-link validation passed.
No QEMU, DMA or CPU qualification was run for this host-only harness change.
The remaining F6.2 targets and the wider roadmap gate remain open.

The reviewed lexical inventory changes from 405 sites/107 sources to 407
sites/110 sources. The only new unsafe function and block are the host libFuzzer
callback and its `from_raw_parts` conversion. The runtime supplies a readable
immutable byte range for this synchronous call; the callback caps length at
65,536, handles zero length without dereference, rejects a null nonempty pointer,
and does not retain the slice. No kernel unsafe operation, assembly or
Send/Sync implementation changes in this slice. The inventory records this
source context; it does not certify libFuzzer or its caller.

## October 13 hardware CPU exception and return qualification

Clean source `818a5b1aa0cb55412e48133c06f114c6b4ac9c92` adds an explicit
`genos-q35-kvm-cpu-v1` qualification variant for four CPU-semantic probes that
TCG could not deliver. No kernel instruction, deliberate probe, fixture mutation
or strict log validator changed. An AST comparison against `9d003cb` confirms
the exception instructions, both fixture builders and both validators are
identical. The remaining CI lanes continue to use TCG.

The new variant requires Linux x86_64, `/dev/kvm`, KVM API 12 and successful VM
creation. QEMU launches with KVM only and an enforced bounded CPU model; QMP
must report `enabled=true` and `present=true` before a result is accepted.
Evidence retains the complete QMP stream, host CPU/kernel identity, source and
image identity, exact command, firmware digest, and hashes of the raw logs.
It explicitly reports the accelerator, QEMU and firmware differences from the
frozen TCG reference. No unavailable hardware fallback is accepted.

Both [user/kernel SIMD probes](https://github.com/ErzenXz/GenOS/actions/runs/38380236022)
pass: real vector 19 terminates/reclaims the user process and deliberately halts
the kernel case. Both [strict return probes](https://github.com/ErzenXz/GenOS/actions/runs/38380236182)
also pass: noncanonical RIP faults at the actual kernel IRET site, and failed
NMI IRET produces the required nested #GP followed by a second external NMI.
Downloaded evidence under `build/remote-evidence/818a5b1/cpu-hardware/` was
replayed through the unchanged validators and all retained log/JSON hashes
were checked. Hosts report AMD EPYC 7763/9V45, QEMU 8.2.2 Ubuntu package
`1:8.2.2+ds-0ubuntu1.18`, and firmware SHA-256
`ad23261d43116abc3747d59a7837fbf578c9586a8993f4eeba064cd07eccb083`.

All 165 host Python tests pass. Fresh local TCG `kernel/de` and `initial-cs`
controls pass with accelerator readback and running-guest checks on the same
clean source. This qualifies these four CPU boundaries on the named hardware
variant; it does not repair TCG, establish complete physical-device support,
close all F1 criteria or advance the Experimental release level.

All **80 required checks pass** on `818a5b1`. The live, read-only success audit
reports `required=80 executed=80 failed=0` and retains the exact check responses,
contract and enforced branch policy under
`build/ci-policy-evidence/818a5b1-hardware-cpu-green/`. No required check or
administrator-enforcement setting was removed. A later documentation head
still needs its own required execution before merge.

## October 13 monotonic clock and immutable coverage campaigns

PR #9 merged at `be6b221ada834de69cd0ccc2942d0dbc3908e705` after the live
success audit verified all eighty required checks on publication head
`ab1b2fe8f2adc58aefd7f751ad33036971946ac8`. The merged tree matched the reviewed
tree exactly. F0.1 is now integrated; the original console checklist advances
from 51/100 to 52/100 without changing its denominator. Independent reference
acquisition/reproduction and the remaining foundation gates stay open.

Clean source `0da9e7cefab8e1c7af33e37f4197ddae1cbea9c3` fixes a concrete timer
regression: separate fallback and hardware counters selected a smaller value
when the first delayed PIT interrupt arrived. The retained old-main fixture at
`build/tick-clock-evidence/1791887746836183000/` reports `before=3 first=1 final=3`
and `monotonic=0`; it remains a failed manifest. The same observation on corrected
source at `build/tick-clock-evidence/1791887746836058000/` reports
`before=3 first=4 final=6`, three real IRQs and all monotonic/fallback/IF flags
equal to one. QMP confirms a running guest after the fixture halts.
Historical replay adds only the missing raw-counter getter; it does not change
the old clock policy. New clock callbacks retire their scoped borrow before
scheduling and before caller IF restoration. No new unsafe block or Send/Sync
implementation was introduced; the reviewed lexical inventory stays at 407
sites across 113 sources.

The coverage runner previously compiled every cached C++ file despite verifying
only locked entries, and reused/overwrote per-target evidence. It now rejects
unexpected files and symlinks, compiles the explicit locked list, fingerprints
the build recipe, serializes runtime-cache updates, and copies the runtime into
each campaign. Rust builds from a retained clean-source archive into private
output; the executed binary is copied into that campaign. Fresh corpora and
recorded nonzero seeds replace implicit mutable corpus reuse. Source revision,
tree/archive, runtime lock/archive, executable, input and output identities are
retained with hashes. Download/build failures and partial timeout logs keep
their own failed manifests instead of overwriting prior results.

The new handle target executes up to 64 fixed records against two production
registries and independent models, checking exact kinds/rights, zero/duplicate
and full-table refusal, revocation, clear and owner isolation. It does not mint
or claim generation guarantees for externally supplied numeric values.
On clean `0da9e7c`, fresh 10,000-case campaigns passed for ELF (58 new corpus
units) and handles (272 new units, 174 coverage counters/694 features), with
all retained hashes checked. Evidence is under
`build/coverage-fuzz/evidence/1791887849514870000/` and
`build/coverage-fuzz/evidence/1791887746690413000/` respectively.

Validation also passed 376 workspace unit tests, 13 compile-fail doctests, seven
parser harness tests, 173 Python tests, strict kernel/harness lint, and a
100,000-mutation all-target parser run at seed zero. Pinned strict-provenance
Miri passed all 136 selected tests plus native allocator stress under
`build/pure-rust-evidence/1791887849602475000/`. The clock scope adds five
interpreted tests; it does not interpret CLI/PIT/IRQ execution.

The new Linux timer and both coverage jobs pass. Required enforcement now adds
those three contexts for a total of 83, with every unrelated protection field
preserved in `build/ci-policy-evidence/clock-coverage-enforcement/`. The final
publication head requires its own complete remote execution. This slice does
not close all F4/F5 ownership, remaining F6.2 targets, masked-latency bounds or
sustained/independent qualification, and GenOS remains Experimental.

All **83 required checks passed** on `0da9e7c`, including the complete system
suite and the new timer/coverage jobs. The live success audit reports
`required=83 executed=83 failed=0`, retained under
`build/ci-policy-evidence/0da9e7c-clock-coverage-green/`. The subsequent
documentation head still requires its own checks before integration.

## October 18 QEMU candidate refresh

The `genos-q35-tcg-v4` candidate changes only the QEMU pin to the installed
`QEMU emulator version 11.1.2`. The Homebrew receipt identifies `homebrew/core`,
stable 11.1.2, an arm64 bottle poured by Homebrew `7.0.7-25-g47b6582`. The
resolved firmware is `/opt/homebrew/Cellar/qemu/11.1.2/share/qemu/edk2-x86_64-code.fd`;
its freshly computed SHA-256 remains
`33090cc07675baa5190d9f1e84bf5176b33bcbfa9bacac522961150cdb6dbb2a`.
Rust reports 1.97.0 (`2d8144b7880597b6e6d3dfd63a9a9efae3f533d3`),
host `aarch64-apple-darwin`, LLVM 22.1.6. Machine/CPU availability, complete
tool output, installed binary/firmware/receipt hashes and the package receipt
are retained under `build/qemu-repin/`. All other profile fields are unchanged.
The old profile preflight rejects exactly `qemu_version`, retained in
`old-reference-check.log`; historical evidence is not relabeled.

Only QEMU 11.1.2 is installed, so the upgrade procedure's same-source old/new
execution comparison remains open. Independent host/reviewer reproduction,
roadmap qualification workloads and candidate promotion also remain open.
This maintenance update does not advance the Experimental release level or
claim that the known TCG CPU-semantic limitations have been repaired.

Local targeted checks passed: six Python reference-profile tests, four Rust
reference-profile tests (`cargo test -p xtask reference_vm --offline --locked`),
and `cargo xtask reference-check`, which reports v4 with
`reference_environment_match=true`. The Python version-mismatch regression now
derives its invalid version from the profile so future pin updates cannot turn
its mutation into a no-op.

The previous commit attempt was blocked by the execution environment: Git could not create
`/Users/erzen/Projects/GenOS/.git/worktrees/00-repin-qemu/index.lock`
(`Operation not permitted`). That run created no commit and did not start
`cargo xtask test`. The metadata permission is now restored; the six Python tests,
four targeted Rust tests and matching reference preflight passed again before
committing this refresh.

The full `cargo xtask test` then passed (exit 0) on clean commit
`af520ebb11e2ecd97559adc0440a6a80b25da149`. Retained output is
`build/qemu-repin/full-test.log`, SHA-256
`7134d29cc820ed967e462127ba07f6b2d54dc745bd17e16e83e8ede093a73a99`.
The run passed all 387 host Rust tests, storage creation/restore/read-only/torn
recovery/unavailable-device checks, serial input, network checks, standalone SDK
execution, memory authority/pressure and construction rollback, all six protection
probes (`nx-data`, `nx-stack`, `wp`, `kernel-text`, `smep`, `smap`), and normal
debug/release acceptance with process cleanup and persistent file I/O. Per-run
validation evidence remains under `build/validation-evidence/`; normal acceptance
manifests and logs are under `build/normal-evidence/1792348515362563000/` and
`build/normal-evidence/1792348544480133000/`. The tree remained clean after the run.
This full xtask suite is not the separate strict CPU/KVM qualification, repeated
boot or sustained-workload lanes; those and the comparison/reproduction limits
above remain open for v4. No test or budget was weakened.

## October 19 bounded frame-buffer use grants (F3.1/F3.2 partial)

The production frame ledger now admits four global kernel-buffer CPU leases or
exclusive device pins. Each use has the full allocation identity, peer and an
independent non-wrapping generation. Exact-token retirement and outstanding-use
release checks prevent stale/replayed use retirement and premature scrub/reuse.
Address lookup cannot recover buffer allocation authority. This is cooperating
kernel bookkeeping; no dynamic driver or user shared mapping is introduced, and
the device-pin probe does not execute DMA. See [FRAME_GRANTS.md](FRAME_GRANTS.md)
and [ADR-0016](adr/0016-bounded-buffer-use-grants.md) for the remaining boundaries.

Targeted native checks passed: 15 frame-grant tests, 15 physical allocator tests,
the exact/ordered memory-evidence regression, kernel library Clippy and the
memory-validation kernel target Clippy with warnings denied. Metadata measured
327,984 bytes for the ledger and 591,760 bytes combined, within the unchanged
328,000/592,000-byte ceilings. Documentation links and the frozen roadmap audit
passed; the checklist stays 52/100. Logs are retained under
`build/frame-grants-evidence/`. The Miri harness requires all 15 grant cases;
no interpreted execution is claimed by these native results.

Unsafe review: the new adapter retirement function requires all CPU references
or device access/translations to retire first. The single new unsafe probe block
owns one real page on the admitted BSP with IRQs masked, publishes no real
references/PTEs/DMA, and checks all bytes before release and before reallocation.
Its device use is simulated. Scoped inventory entries are updated only for this
item's six Rust files. The inherited inventory already differs in unrelated
capability/network/storage/VFS/shell/parser files; those entries are deliberately
not accepted by this change. Full-suite and VM execution results are recorded below.

`cargo xtask test-memory` and then the full `cargo xtask test` passed (exit 0)
on clean implementation commit `b16ffdb7d734a64d73019ff5846d87adb802e665`. The full run passed
411 host Rust tests, storage creation/restore/read-only/torn/unavailable cases,
serial input, deterministic network and no-HTTP cases, standalone SDK execution,
memory authority/pressure/copy/translation and ten-cutoff construction rollback,
all six exact-address protection faults, and normal debug/release acceptance.
The new exact buffer-use record appears in the real-memory probe; the normal
kernels exclude it. No tests or metadata budgets were weakened.

Retained evidence: `build/frame-grants-evidence/full-test.log`, SHA-256
`1ed603f2db3ddb389135c0d74827aeb7ed3b8f7cfe4ff0c37159c64f4ca6b4f5`; the targeted memory log/serial and a
command/commit/hash manifest are in the same directory. Individual VM evidence
remains under `build/validation-evidence/`, `build/exception-evidence/` and
`build/normal-evidence/`. Two pure-Rust harness unit tests also passed; Miri itself
was not run for this slice.

The separate unsafe-inventory check remains nonpassing for inherited source
context drift. The same mismatch reproduces against an immutable archive of base
`9e420154c02b2b3f89563dd97cdced536d27c22e`; both outputs are retained as
`unsafe-base-drift.log` and `unsafe-inherited-drift.log`. This item's scoped entries
match; unrelated baseline entries remain unchanged. F3.1/F3.2 stay partial: user
shared mappings, dynamic-driver adoption and hardware quiescence, raw-reference
auditing and SMP retirement remain open. This evidence commit changes only docs;
the executable source is the tested implementation commit above.

### F3.1/F3.2 close-out audit continuation

The [acceptance checklist](FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence)
enumerates both roadmap items and their explicit remaining-work paragraphs.
Both remain **Partial**: user shared mappings, dynamic-driver adoption/real
device quiescence, complete raw-reference/direct-alias retirement and device
isolation have no complete local proof. These are missing software/qualification,
not an unavailable independent reviewer or multi-day dependency. SMP remains
outside the admitted-BSP profile and requires its future shootdown protocol.

The bounded audit found unrestricted static table references on paths where the
MMU may update A/D flags. Paging now uses bounded volatile entry reads/writes
through the production pure helper, with copied entry values and parent/slot
rollback records. Clone rollback also unlinks each edge before releasing its
child. No allocation, metadata, descriptor, ABI or image budget changes.

Targeted local execution passed five page-table tests natively and under pinned
`nightly-2026-09-21` Miri with strict provenance/seed 1, 15 grant tests, 15 bitmap
tests, 15 compile-fail documentation tests (including two address-only grant
forgeries), both kernel-library and memory-validation-target strict Clippy,
formatting, Markdown links, two pure-harness tests and the frozen roadmap audit.
The parent-edge invariant runs at every clone cutoff and successful destruction.
Removing the unlink in a disposable source copy makes that regression fail at
the owned-parent assertion; original source passes. Local logs and command/hash
records are retained in `build/f3-close-evidence/`.

The first Miri attempt could not create its default external sysroot cache under
the workspace sandbox. A disposable writable sysroot completed setup and all
five interpreted tests; it was deleted afterward. Both attempt logs remain.
No undefined-behavior check was disabled and no native fallback counted as Miri.

Unsafe review covers only `frame_grant.rs`, `page_table.rs` and `paging.rs`:
private grant fields and compile-fail examples, bounded live raw entry access,
MMU flag-update tolerance without Rust references, parent/slot lifetimes and
unlink/invalidation/release ordering. The scoped inventory entries match those
sources. The repository-wide inventory check still reports unrelated inherited
source/context drift; it also fails on an immutable archive of starting commit
`40a46f4198e2d4c787e77b418dd936c4f2524b18`. The base/current logs and exact remaining
paths are retained alongside the scoped review. Unrelated entries were preserved.
The first clean-commit `cargo xtask test` on `d338bed` passed all host tests but
failed the unchanged 30-second serial-input deadline before issuing its shell
challenge. The guest was still performing ordinary shell storage work, without
a fault marker. A focused `cargo xtask test-serial` retry also expired during
process-generation work. Both failures are retained at
`build/f3-close-evidence/attempt1-full-test.{log,json}`, `serial-retry.log` and
validation runs `1792419377185353000` / `1792419464795800000`. No environmental
cause is established by those logs alone. The tiny volatile access adapter and
helper are now always inlined to remove added debug call layers while preserving
all bounds checks/access ordering; five native page-table tests and strict
memory-validation-target Clippy still pass. The full gate must be rerun on that
committed adjustment, without increasing any deadline.

Clean adjustment `1637bd9` also failed: normal serial boot reached `GENOS_READY`
at 47,721 ms but expired at its unchanged 60-second deadline without the challenge
response (`build/validation-evidence/1792419603683285000/serial/`). Its full result
is retained as `attempt2-full-test.{log,json}`. The untouched clean starting
commit passed a focused serial comparison, whereas the adjusted branch again
missed that gate (`baseline-serial.{log,json}`, `serial-inline-retry.log`). Host
load varied; those results do not justify declaring the failure unrelated.

Private inactive-tree validation/teardown now uses copied raw entry values after
the existing live/inactive-root admission and CR3 retirement; hardware cannot
write these owner-private entries. Potentially active/shared tables retain
volatile accesses. This preserves the no-table-reference boundary without the
volatile-call overhead on every empty private slot. Six native page-table tests,
strict memory-validation-target Clippy and the focused serial gate passed
(`serial-inactive-entry.log`, validation run `1792419875277448000`). The peer
review checked both call sites and recursive paths against BSP, owner, root,
translation and DMA lifetime requirements. The full unchanged gate remains
required on the next clean implementation commit.

#### Final retained results for this bounded slice

Clean implementation `bc4857dc42c48409d0a0031087828bda554de941` passed
`cargo xtask test-memory` (66.90 seconds), all six page-table cases under pinned
Miri, and the full run's 625 host Rust tests (492 kernel, 37 shell, 72 build tool
and 24 ABI unit/integration/documentation cases). The memory VM retains the exact
ownership/buffer-use/translation records, all 32 heap allocation cutoffs, all ten
process-construction cutoffs and exact frame recovery at
`build/validation-evidence/1792420425307434000/serial-memory/`.

The remaining full-suite components were executed separately on that same clean
commit: `test-sdk`, `test-protections` (all 52 exact-address CPU cases across four
feature profiles), `test-release` (normal debug and release), `test-recovery`
(including shell fault/missing disk/failed flush) and `test-session-recovery`
(CPU fault and replacement allocation failure) all passed. Their command, source,
elapsed-time and log-hash records are in `build/f3-close-evidence/remaining-gates.json`.
Every command retained a clean tree. This is component evidence, not a single
passing full suite.

`cargo xtask test` on that commit **did not pass**: after six successful
storage/serial phases, the network guest reached readiness and completed passive
stream/DNS proofs, but required HTTP proofs were absent at the unchanged
120-second deadline. That failure is retained in
`attempt3-full-test.{log,json}` (log SHA-256
`f614d93d5d2c62d72ac57f57be8361815ca208e09afae6183d136705bdc41957`)
and `build/validation-evidence/1792420154053932000/network/`.
The unchanged commit subsequently passed that deterministic HTTP/concurrent-stream
fixture, but its no-HTTP variant expired at the unchanged 30-second deadline.
Untouched clean starting commit `40a46f4198e2d4c787e77b418dd936c4f2524b18`
also passed HTTP and failed that same no-HTTP deadline, with no F3 changes:
`baseline-network2.{log,json}` and
`build/validation-evidence/1792420721705925000/network-without-http/`.
A separate baseline attempt could not bind the shared fixed fixture port 18080
(`baseline-network.{log,json}`). No specific cause of the earlier HTTP timeout
is asserted from these observations. The current shared-host qualification
remains nonpassing; no deadline or assertion was weakened.

The commits are retained under the task's environmental-failure exception:
the no-HTTP deadline failure reproduces independently of this change, the HTTP
fixture passed on unchanged source, and every other full-suite component passed
separately. An isolated run meeting the existing budgets is still required for
a whole-suite pass. The [tracked result summary](F3_CLOSE_OUT_EVIDENCE.json)
retains source identities, command outcomes and log hashes. Temporary sysroots,
mutation fixtures and baseline archives were deleted by their scoped temporary
directories; no user data or shared caches were removed. The inherited
14-source unsafe-inventory drift remains nonpassing and separate from the three
reviewed source entries, which match. F3.1/F3.2 remain unchecked for the missing
criteria in their checklist, independently of this test-environment limitation.


### October 20 read-only user sharing and current-consumer audit

Clean implementation `78c7752017851f58902b741ea5641f2828b96dee` passed
`cargo xtask test` locally in 1231.366 seconds with a clean source tree before and
after. This includes 561 kernel host tests, the real-memory sharing/rollback lane,
all 52 exact-address CPU protection probes, normal debug/release and recovery
boots, storage selection/transfer, SDK, session recovery, scripting, pipelines,
power and console workflows. All 20 frame-grant tests separately passed pinned
Miri with strict provenance/seed 1. Formatting, strict library/complete-kernel
Clippy, the lexical unsafe inventory, Markdown links, 16 compile-fail examples,
metadata budgets and two pure-Rust harness validator tests also passed.

[Retained results](evidence/f3-sharing/README.md) include exact command/source
identities, hashes, full logs, the real memory serial log and environment manifest.
The first full run on `f43ac6b` failed because the no-HTTP lane unexpectedly
completed TCP with 65 bytes; that log remains retained. The complete retry passed
with unchanged network code and test budgets; the initial cause was not conclusively
diagnosed. Miri's first default-cache attempt was denied by the filesystem sandbox;
explicit `/tmp` sysroot setup used installed sources offline and the final run passed.

The [F3 checklist](FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence)
now records bounded read-only user imports, creator/borrower teardown and the
complete current reusable-page consumer audit, including validation-only raw
reads. The sharing VM probe checks RO/NX admission/copy-out denial and actual CPU
loads after revocation/remap; it does not add imported-leaf Ring 3 write/execute
fault fixtures. Both F3.1/F3.2 remain partial: dynamic-driver adoption, real device
quiescence/translation retirement and device isolation are missing software work.
Future SMP remains unqualified with AP admission disabled. No remote CI or
physical-machine result is claimed.

## October 19 phase-local XSTATE qualification (F1.2 partial)

Clean source `a115bd98d688f747020aa0787dc7cec9ead9dbea`, based on `2baff7e`,
strengthens the existing bounded FXSAVE64 policy's validation. It changes no
enabled CPU component, native ABI or storage format. Rollback uses the matched
older kernel/userspace bundle; no migration is required.

The earlier fixture did not require a PIT preemption with its distinct MMX
values live, and an absolute timer total could satisfy the pending-x87 wait
before that phase began. The new fixture measures new timer increments within
each phase: at least two for x87, two for MMX and one with pending x87 state.
Both payload phases cross direct and yielding syscalls. Each round now includes
a #UD peer with MMX values live, a pending-x87 #MF peer and a normal exit.
All snapshots, final captures, reused initial state and frame/process cleanup
must match before success. The memory variant sweeps allocation budgets through
three-peer construction, including failure after zero, one and two built peers.

Executed locally with Rust 1.97.0, QEMU 11.1.2 and matching
`genos-q35-tcg-v4` preflight:

- `cargo test -p kernel --lib xstate`: 5 passed.
- `cargo test -p xtask`: 47 passed, including absent, duplicate, reordered and
  forged phase evidence and rejection of the old fourteen-preemption minimum.
- CPU-feature and exception Python harness regressions: 8 and 10 passed.
- Formatting, the validation/memory kernel build, strict kernel-binary Clippy
  and Markdown link checks passed.
- `cargo xtask test-memory`: passed on the clean commit. The manifest is
  `build/validation-evidence/1792365099293762000/serial-memory/manifest.txt`;
  its serial log records 26 preemptions, four expected faults across two rounds,
  all six fresh images and `USER_XSTATE_ROLLBACK_OK partial=0,1,2 reclaimed=true`.
- `cargo xtask test`: passed on the same clean commit, including host tests,
  storage/network/serial phases, standalone SDK, memory rollback, all six
  protection probes and normal debug/release boots. Output is retained in
  `build/f1.2-full-test.log` (SHA-256
  `593fd38cdd452240647e5667e85f73b8409d802d7c07c83b9e0d143fd5389c24`).
  `build/f1.2-evidence-index.txt` lists the independent phase manifests.
  The full-suite memory manifest is
  `build/validation-evidence/1792365336715128000/serial-memory/manifest.txt`.

Unsafe/assembly review covered the Ring 3 counter scratch registers, bounded
private-data offsets and #UD branch, and unconditional reclamation with failure
injection disabled before cleanup. No new unsafe site was added. Changed-file
lexical inventory records are reconciled; the repository-wide checker still
reports unrelated source drift already present at `2baff7e`, including network,
storage and console sources. Those records were left unchanged in this slice.

F1.2 remains partial. This is a reference-VM test of the enabled legacy state,
not exhaustive FP/status/flag interaction coverage, an actual #XM qualification
on this TCG version, broader CPU/firmware admission, nonzero TLS/debug APIs, SMP
or physical-hardware qualification. The previously retained #XM failures and
separate KVM evidence remain historical results; this run does not replace them.


## October 19 post-batch serial timeout investigation

Clean merged source `09ccac1a14720e7addc5318b69fd68c61426cba8` contains
Z-f2.3-cpuaccess, AA-n2.2-ipv6nd and AB-hdma (merge commits `f8641ad`,
`a172c56`, `09ccac1`). The reported full-suite failure is retained at
`build/validation-evidence/1792409827090719000/serial-input/`. Its manifest
records readiness at 28,818 ms of the existing 30,000 ms total deadline,
leaving 1,182 ms for `uname`, the fresh nonce round trip and the mandatory
500 ms post-response observation. Both commands completed with the exact
visible and diagnostic responses from the same Ring 3 process; QEMU stderr
is empty. `response=true` reports the nonce proof, not completion of that
observation window. The run correctly failed its wall-clock liveness bound.

The evidence supports load-induced flakiness rather than a merged-batch
regression. The validation harness and serial command are unchanged from
pre-batch `7ce0e7e`. The serial lane uses `-net none`, so the added DMA and
IPv6 paths are inactive. The new CPU heap probes require
`memory-test-faults`, which the serial lane does not enable. Review of the
merge diffs found no conflicting boot/validation behavior. Unchanged HEAD
and an isolated clean pre-batch control both passed the original deadline
on the same matching `genos-q35-tcg-v4` environment (Rust 1.97.0, QEMU 11.1.2):

| Run | Source | Ready (ms) | Complete (ms) | Result |
|---|---|---:|---:|---|
| Reported full-suite serial lane | `09ccac1` | 28,818 | — | Deadline exhausted |
| `cargo xtask test-serial` rerun | `09ccac1` | 15,402 | 16,901 | Passed |
| Isolated `cargo xtask test-serial` control | `7ce0e7e` | 14,086 | 15,573 | Passed |
| New full-suite serial lane | `09ccac1` | 14,203 | 15,591 | Passed |

These are diagnostic observations under variable host load, not a controlled
performance benchmark. The successful runs needed about 1.5 seconds after
readiness, exceeding the failed run's remaining budget. No kernel or harness
change, deadline increase, retry policy, or evidence relaxation was needed.

The complete `cargo xtask test` then passed (exit 0) on clean `09ccac1`:
595 host Rust tests, 16 protection-harness regressions, storage and serial
acceptance, both network variants, standalone SDK execution, memory rollback,
all 52 exact-address CPU protection probes across four feature profiles,
and normal debug/release and recovery boots. All ten validation, 52 CPU-profile
and three normal/recovery manifests report success for the tested source.

Retained evidence is under `build/post-batch-timeout-qualification/`:
`original-timeout/`, `head-serial-rerun/`, `base-serial-control/` and
`full-suite-serial/` preserve the corresponding manifests and serial/QEMU logs;
the baseline command/build output is `base-serial-control.log`.
`full-test.log` has SHA-256
`3d1094ad8b6d269f9926d6952499960158b0cd2bf88a6b9064ecdee8e968255b`.
`full-evidence-index.json` lists the complete suite's individual manifests,
source identities and hashes; its SHA-256 is
`e633c781b210b92ea9f1079efd25c27bbcd8f53ef63c365640996bd740b3cbe3`.
`SHA256SUMS` also covers the retained control and failure artifacts. This
documentation commit changes no executable source from the tested commit.

## October 19 AC/AD/AE merged acceptance and roadmap audit

The complete `cargo xtask test` passed (exit 0) on clean merged source
`71266684eebee1b0634405c892e9f05e4e920f04`, containing AC-close-c1-spawn,
AD-close-c1-streams and AE-close-c2-cd. No executable source, test, assertion,
marker, deadline or observation window was changed during qualification.
The run passed 605 host Rust tests, 16 protection-harness regressions, all ten
validation/storage/network/SDK/memory boots, all 52 exact-address protection
probes across four CPU feature profiles, and normal debug/release and recovery
boots. The validation and normal manifests match `genos-q35-tcg-v4`; protection
manifests identify their explicit CPU feature variants. All 65 manifests report
passed and the same clean source commit.

Two earlier full attempts failed unchanged timing gates: serial-input at
30,000 ms and deep serial at 60,000 ms. Two isolated merged-source serial
attempts also failed. A clean isolated pre-batch `22fcdc1` serial control failed
the same 30,000 ms deadline even earlier in boot. On unchanged merged source,
storage-create readiness varied from 23,769 to 55,804 ms; the successful full
run's serial-input lane completed in 21,228 ms. Host load averages during the
investigation were roughly 14–26. These observations support variable host
contention rather than a demonstrated semantic merge defect; they are not a
controlled performance comparison. Review of the shared construction, registry
and cleanup paths found no concrete merge bug. The third full attempt passed
without changing source or scheduling policy. Failed attempts remain failed in
their retained manifests.

### Retained merged-source evidence

`build/batch-ac-ad-ae-qualification/evidence-index.json` records paths and
SHA-256 hashes for the complete passing run, earlier failures, fresh narrow
normal passes and baseline control. It indexes ten passing validation manifests,
52 passing protection manifests and three passing normal/recovery manifests.
The baseline checkout and its 335.5 MiB of rebuildable output were removed;
its command log and failure artifacts remain in this qualification directory.
No build artifact is committed.

| Proof | Retained artifact |
| --- | --- |
| Complete passing command output | `build/batch-ac-ad-ae-qualification/full-test-3.log` |
| Earlier full failure output | `build/batch-ac-ad-ae-qualification/full-test-2.log` |
| Clean pre-batch serial control | `build/batch-ac-ad-ae-qualification/base-control/1792413360294945000/serial-input/` |
| Full validation, including directory-manager and stream fixtures | `build/validation-evidence/1792413891328845000/serial/` |
| Serial-input round trip | `build/validation-evidence/1792413931461603000/serial-input/` |
| Physical spawn rollback, stream lifecycle and allocation cutoffs | `build/validation-evidence/1792414109889027000/serial-memory/` |
| Normal debug command transcript | `build/normal-evidence/1792414587044875000/normal-debug/` |
| Normal release command transcript | `build/normal-evidence/1792414649221269000/release/` |
| Recovery transcript | `build/normal-evidence/1792414710836198000/recovery/` |

The passing full-output SHA-256 is
`ad6bc7497a4ab8baa93f7c3b0419aab956fd37f175d8e0e1e1867458c7ed365e`;
the index SHA-256 is
`01df9102866c28db7678c8a7b64fb4a3d52a3c8621c69c369a95f104548da2a6`.

### Skeptical roadmap closure audit

Diffing `ROADMAP.md` against pre-batch
`22fcdc194864def7b4dcd57d16292b16de24b6ed` initially identifies exactly one
new checked item: C2 command execution. Its historical branch artifact paths
were absent locally, so this audit uses fresh passing evidence above. Every
criterion has retained production-facing tests; C2 stays checked. The stream
item's historical aggregate-gate blocker is now resolved. Its separately audited
criteria below justify checking it as part of this qualification. No item needs
reverting to Partial. These are bounded local proofs, not remote or physical
hardware qualification.

| Roadmap criterion | Actual retained test and passing execution |
| --- | --- |
| C2 `cd`, `pwd`, relative paths | `userspace/shell/src/parser.rs` directory-command tests; `kernel/src/path_policy.rs` real-VFS traversal tests; `run_directory_scope_probe` in `kernel/src/userspace.rs` checks directory-handle adoption, failed cwd changes, copy-out, inheritance and stale authority. Full validation passes; both normal transcripts exercise relative file operations and session cwd reset. |
| C2 quoting and escaping | Parser tests decode adjacent quoted fragments/empty words and reject unterminated quotes/trailing escapes and exceeded bounds. Both normal transcripts visibly verify quoted/escaped writes, read-back and nonmutation after rejected input. |
| C2 general named launch | `tools/xtask/src/programs.rs` installs `C2-NAMED.APP`, absent from shell verbs. Both `normal_boot.rs` transcripts launch that mixed-case quoted name with a relative argument; explicit `run NAME PATH`, built-in precedence, invalid name/ELF/ABI, repeated failed construction, job exhaustion and subsequent successful launch are asserted. Lookup is over arbitrary immutable installed names; search paths, multiple arguments and mutable ELF loading remain outside this closure. |
| C2 exit-status reporting | Both normal transcripts require `wait` statuses 0, 2 and 137 and reject live/reaped jobs. The full memory gate also passes `stored_program_probe.rs` stale-control and failed-reap-copyout tests. `ps` renders terminated statuses; no shell status variable is claimed. |
| C2 confinement below the shell; normalization is not authority | `path_policy.rs` tests a narrower `/USER` root, prefix confusion and traversal-before-normalization. Parser tests preserve quoted parent components for kernel checks. The real-manager directory probe rejects forged/stale/wrong-kind/wrong-rights handles; both normal transcripts reject root/intermediate escapes with unchanged cwd/content. The transcript harness requires exact final frame recovery. |
| C1 bounded streams and partial I/O | `stream.rs` tests admission/rollback/exhaustion, exact wrapped bytes and transfers larger than the buffer. Actual Ring 3 assertions in `stream_probe.S` require a 40-byte write to return 32, backpressure and 7/25-byte reads, plus copy-failure atomicity. Full validation and memory gates require the exact successful stream marker. |
| C1 stream readiness | `waits_are_exact_one_shot_cancelable_and_recheck_readiness` tests token semantics; `stream_probe.rs::lifecycle` first requires real parked Ring 3 callers, then verifies data/space and terminal wakes. Both gates pass. |
| C1 stream EOF and broken-peer errors | `writer_death_drains_bytes_before_eof_and_wakes_empty_reader` asserts queued-byte draining; `reader_death_wakes_full_writer_with_broken_peer_and_reclaims` asserts the opposite terminal case. Ring 3 checks EOF readiness/read-zero and the distinct broken-peer write error; exit/fault/kill scenarios verify both terminal wake directions. |
| C1 stream cancellation and close | Real syscall 60 cancels a parked waiter and rejects replay; the assembly asserts the canceled result. Host tests enforce exact one-shot cancellation and stale-token denial. Actual close/reuse, close while parked, exhausted-pool readmission and stale-handle checks pass, with exact frame/process/stream baselines after each lifecycle scenario. |
| C1 structured message/handle transfer stays separate | `endpoint.rs` retains the structured message protocol and host tests. `stream.rs` transports raw bounded bytes; explicit grants use a separate syscall and typed registry authority. Transfer tests assert donor revocation and byte preservation, rather than interpreting payloads as capabilities. |

Native capability-explicit spawn remains unchecked: physical rollback now has
passing merged evidence, but complete-request syscall/startup delivery, trusted
manager registration, slot/handle publication with stdio grants and coordinator
lifecycle integration still lack the required end-to-end implementation/proofs.
This documentation commit changes no executable source from the passing commit.
## October 19 AF/AG/AH merged acceptance and roadmap audit

The complete `cargo xtask test` passed (exit 0) on clean merged source
`6856d5436d8c71f7ff56c02f59efeb43fe8ad73a`, after AF-close-c3-pipes,
AG-close-c4-exit and AH-close-c4-failtests. This documentation-only follow-up
changes no executable source from that tested commit. No tests, deadlines,
fixtures or acceptance requirements were weakened or skipped.

The run passed 622 host Rust tests, 16 CPU-protection harness regressions,
all 52 exact-address CPU protection probes across four feature profiles,
storage/serial and both network variants, SDK execution, physical allocation
rollback, normal debug/release boots, recovery remount/status/export, all three
session-failure cases and both session-recovery fixtures (plus their ten harness
regressions). The three session-failure cases exercise real shell UD2 exhaustion,
absent-controller shell use and an injected final ATA flush error. Session
recovery exercises usable replacement after a Ring 3 UD2 and real replacement
allocation failure into inspection/export.

Retained local evidence:

- Aggregate output: `build/af-ag-ah-qualification/full-test.log`, SHA-256
  `8e9c058499e30498543142390221cc07514642410efd89c34c259773e86bf827`.
- Manifest/log/fixture hash index: `build/af-ag-ah-qualification/evidence-index.json`,
  SHA-256 `f21f6fefe2ef41d6991d8cd98cc90b8cd479e15e85aeebdd233c6828369557cb`.
  It indexes this invocation's 84 passing manifests, including aggregate and
  individual CPU-profile manifests; those are not 84 independent test cases.
- Normal debug, release and recovery: `build/normal-evidence/1792418474310582000/`,
  `1792418545823844000/` and `1792418608144358000/`, respectively.
- Session failures: `build/session-failure-evidence/1792418667681363000/ShellFault/`,
  `1792418671762889000/MissingDisk/` and `1792418678493636000/FailedFlush/`.
- Both session-recovery fixtures: `build/session-recovery-evidence/1792418685988179000/`.

The first full attempt and a narrow `test-serial` rerun failed the unchanged
30,000 ms serial-input deadline before readiness/challenge. Their manifests and
serial logs remain at `build/validation-evidence/1792417679061797000/serial-input/`
and `1792417724830525000/serial-input/`; narrow aggregate output is
`build/af-ag-ah-qualification/serial-rerun.log`. Both logs end during progressing
launch/reclaim/kill/reap work in the unchanged process-generation stress probe,
with empty QEMU stderr and no panic. Review found no batch change to that probe,
serial policy or boot ordering. Earlier pre-batch qualification above records
the same timing failure. The second full attempt passed unchanged, including
serial-input at `build/validation-evidence/1792417875958404000/serial-input/`.
Together these observations support host-load timing variability; they do not
justify a semantic source fix or a relaxed deadline.

The skeptical checkbox audit compared `ROADMAP.md` against
`b7ad25f2df1e07b37afbc8cdeea95dfb8b472db3`: **zero checkboxes changed to `[x]`**.
The changed C3/C4 items remain unchecked with explicit Partial notes; the existing
checked QEMU-host-controls item is unchanged context. No checkbox reversions
were required. Historical branch aggregate artifacts named in the C3/C4 documents
are absent from this worktree; this qualification uses fresh merged-source
evidence instead. The roadmap now distinguishes historical branch results from
the merged run and continues to list the missing guest integration criteria.


## October 19 AL/AM/AN merged acceptance and roadmap audit

The complete `cargo xtask test` passed (exit 0) on clean merged source
`6be6680fbde26b2ebea9d571184d9b2738dbb189`, after AL-close-c2-tools,
AM-close-c3-jobs and AN-close-c3-script. No failures occurred and no code fixes
were needed. This documentation-only follow-up changes no executable source
from that tested commit. No tests, fixtures, deadlines or acceptance requirements
were weakened or skipped.

The run passed 644 host Rust tests, storage/serial and network acceptance, SDK
execution, physical allocation rollback, 16 protection-harness tests, all 52
exact-address CPU protection probes across four feature profiles, normal
debug/release boots and recovery remount/status/export. All three session-failure
cases, ten session-recovery harness tests, both guest session-recovery fixtures,
seven scripting-harness tests and all ten normal/validation scripting cases passed.

Retained local evidence:

- Full output: `build/al-am-an-qualification/full-test.log`, SHA-256
  `ec2d0507afcaa247be20afdf5f1ef6c8dd096c6ea0b3142b86bde9150af89c6b`.
- Index of this invocation's 94 manifests, including aggregate/profile records
  (not 94 independent cases): `build/al-am-an-qualification/evidence-index.json`,
  SHA-256 `27bdb334e3ebf93c8f29906552d56a252fb7b8168b3263ddddccd575473f50cb`.
- Scripting fixtures, manifests, commands and transcripts:
  `build/scripting-evidence/1792431717037939000/`.
- Normal debug, release and recovery campaigns: `build/normal-evidence/1792431429395208000/`,
  `1792431505706112000/` and `1792431576379952000/`.
- Both session-recovery fixtures: `build/session-recovery-evidence/1792431664217329000/`.

The skeptical roadmap audit used base
`cc81b36f757e133055e52854317350cee829cd6f`. Exactly one item became checked:
C3 scripting. Every criterion has passing tests and retained guest evidence:

- **Small documented language:** `script::tests` execute sequential commands,
  comments/CRLF/quotes, local variables, data-only substitution, conditionals and
  nested/zero-count loops. Guest session fixtures execute the production engine
  and actual echo/cat/touch/write/append/pwd/cd adapters in both boot modes.
- **Startup/configuration:** host file/startup tests and guest absent-file,
  lowercase startup/cwd/relative-file use, malformed, unreadable and runtime-error
  fixtures exercise the documented production startup policy.
- **Actionable errors:** host parse/load/runtime assertions and guest exact
  path/line/message proofs cover failed commands, syntax, undefined variables,
  line/work exhaustion and unavailable paths, followed by usable nonce echo/pwd.
- **Advertised syntax has execution semantics:** parser tests enforce one source
  path; whole-source admission rejects recursive source, session exit and
  unsupported commands before effects. The documented bounded grammar matches
  the exercised language and explicitly lists unsupported features.

All ten fresh scripting manifests identify clean `6be6680` and passed status.
Their retained artifact hashes were independently checked, and all ten serial
logs replayed through the ordered acceptance parser to completion. No checkbox
reversion is warranted. The C2 file-tool and C3 pipeline/job items remain unchecked
with explicit Partial notes. Stale scripting branch artifact references were
replaced with this retained campaign; focused file-tool branch evidence is now
clearly distinguished from merged acceptance. No remote CI result is claimed.


## October 19 F1.2 close-out audit

The [complete acceptance checklist](CPU_STATE.md#f12-acceptance-checklist-and-evidence-map)
maps F1.2 to implementation and evidence. The audit found that the former six
peers replaced their x87 payload with MMX before every terminal fault. Two new
x87-live #UD peers close that payload gap. Eight fresh/reused images now cross
at least thirty phase-relative preemptions; the four-peer allocation sweep adds
failure after three constructed peers. Existing direct/yield, pending #MF,
selector, byte-corruption, parser-negative and cleanup checks remain required.
Private masked MXCSR status bits are nonzero as well as rounding controls.

The new strict `test-xstate-metadata` command adds distinct nonzero FOP/FIP/FDP
patterns through the same real boundaries. On pinned QEMU 11.1.2 TCG these
fields read back zero and the oracle rejects the run. No failing comparison,
original test or budget is removed. The new validation-only feature separates
this additional qualification from the existing payload gate. F1.2 remains
**Blocked:** a backend preserving those architectural fields, such as x86 KVM,
is unavailable on this macOS arm64 host. Historical #XM hardware proofs do not
establish this new nonzero-metadata criterion.

### Executed local evidence

The full regression gate passed on clean implementation commit
`c4e1dd08fd8525d712f63067b828cf420c553a7a`. The reviewed follow-up
`27c7b9022c77e041147a17919b4b79c3263efd2e` changes only the standalone Python
metadata runner and its host regressions: it completes at the metadata cleanup
proof, before unrelated VFS/runtime startup. Kernel, xtask, ABI, bootloader,
userspace and Cargo inputs are identical across those commits. No full-suite
result on the follow-up is implied; its changed runner was tested separately.
Both use Rust 1.97.0, QEMU 11.1.2 and the matching `genos-q35-tcg-v4` preflight.

- `cargo xtask test`: **passed** on clean `c4e1dd0`. This includes 507 kernel
  host tests, 74 xtask tests, storage/network/serial phases, standalone SDK,
  memory rollback, all 52 protection probes across four feature profiles,
  normal debug/release/recovery, two session-recovery cases and ten scripting
  cases. Output is retained in `build/f12-close-out/full-c4e1dd0.log`, SHA-256
  `0dca137442e8afcce360b203bd728f58bc31d9234d6be9dd139c6dc3bf47c3b9`.
  `build/f12-close-out/full-suite-manifests.json` indexes 91 retained manifests.
  The memory proof is
  `build/validation-evidence/1792432792704740000/serial-memory/manifest.txt`:
  eight fresh/reused images, six selected faults, 30 preemptions and
  `USER_XSTATE_ROLLBACK_OK partial=0,1,2,3 reclaimed=true`.
- Strict-feature host XSTATE tests: **6 passed** on `27c7b90`; standalone
  metadata harness regressions: **3 passed**, including completion before
  later boot. CPU-backend/CPU-feature/exception Python regressions passed
  **9/8/16**. Strict kernel-binary metadata-feature and xtask Clippy, formatting,
  Markdown links and the unchanged 56/100 progress audit pass.
- `python3 tools/test_xstate_metadata.py --cpu-backend tcg`: **failed**, exit 1,
  on clean `27c7b90`. Its manifest is
  `build/xstate-metadata-evidence/1792433732369330000/manifest.json`.
  All four peers report `loaded=0 loaded_preemptions=0`: the immediate
  FXRSTOR64/FXSAVE64 snapshot, before the first syscall or preemption, contains
  zero FIP/FDP instead of the distinct nonzero pattern. The final source/log/
  image identities and QMP TCG readback are retained. After all four peers are
  reclaimed the exact record is
  `USER_XSTATE_FAILURE_CLEANUP frames_restored=1 active_restored=1`, followed by
  `USER_XSTATE_FAILED`; neither is accepted as success.
- `cargo xtask test-xstate-metadata`: **failed**, exit 1, on the same clean
  source with the same strict comparisons. The manifest is
  `build/validation-evidence/1792433803388439000/serial-xstate-metadata/manifest.txt`.
  The command successfully restores the production image after the failed run.
- `python3 tools/test_xstate_metadata.py --cpu-backend kvm`: **failed** at
  preflight, exit 1, on clean `27c7b90`: `KVM qualification requires Linux x86_64`.
  `build/xstate-metadata-evidence/1792433733618626000/manifest.json` retains
  this unavailable dependency without attempting a fallback or build.

The [tracked evidence index](F12_CLOSE_OUT_EVIDENCE.json) records command
outcomes, exact commits, manifest/log hashes, scope and remaining action.
The structural log fixtures in xtask were updated to the stronger record shape;
they are parser inputs, not a substitute for the live manifests above.
The immediate user snapshot fails before its first syscall, with zero recorded
PIT preemptions. No kernel comparison or existing test/budget was weakened to
hide this environment limitation.
F1.2 remains **Blocked** until a backend preserving nonzero FOP/FIP/FDP passes
that unchanged strict criterion, including reuse and cleanup.

Unsafe/assembly review covers the new Ring 3 in-place snapshot (aligned offset
512, wholly inside the owned data page), fourth-peer #UD before MMX replacement,
phase counters and unconditional reclaim before failure reporting. No new unsafe
site or production ABI is introduced. Scoped lexical inventory records match.
The global inventory checker remains nonpassing for inherited, unrelated source
changes at the starting commit; its exact drift and output are retained in the
tracked index. Those records were left unchanged. Rollback uses a matched older
kernel/userspace bundle; there is no format migration. No remote CI, physical
CPU or release-level advancement is claimed.

## October 20 F1.2 evidence refresh and bounded runner

F1.2 remains **Blocked** on nonzero x87 metadata qualification. The clean-source
implementation tested here is `57131ef18264135c37411e791ef763647290f959`.
No kernel, userspace, ABI, CPU profile, comparison, test budget or roadmap
criterion changed. The runner now bounds each QMP connection to ten seconds,
64 messages and 1 MiB of input. Chunked reads check the overall deadline even
when a peer trickles bytes or continuously sends asynchronous events.

The prior F1.2 index's original `build/` artifacts were absent in this worktree.
Its historical results and hashes remain historical records. Fresh raw text
proofs, manifests, fixture patches and their SHA-256 mappings are now tracked
under [the current evidence index](evidence/f1.2/index.json), so deleting
regenerable `target/` and `build/` output does not remove this qualification
record. The documentation-only evidence follow-up does not imply a full run on
that later commit.

### Criterion-to-evidence map

The [acceptance checklist](CPU_STATE.md#f12-acceptance-checklist-and-evidence-map)
retains six implemented criteria and one blocked criterion:

| Criterion | Retained current-source evidence |
| --- | --- |
| Process-visible register inventory | [XSTATE host tests](evidence/f1.2/metadata-host.txt), [21 CPU admission/ISA/reset cases](evidence/f1.2/cpu-features.txt), per-case manifests/serial/fixture records in the index, and the inventory's explicit private/fixed/denied/observation policies |
| Bounded CPUID-validated eager policy | Required-feature/control-mode rejection host tests; actual missing-feature and injected FXSR/SSE sample cases; [live policy readback and entry/return payload trace](evidence/f1.2/payload-memory/serial.txt) |
| Justified narrower fallback | AVX, XSAVE, XGETBV, WRPKRU, WRFSBASE/WRGSBASE, debug/MSR and fast-entry denial plus inherited-state reset in the 21-case campaign; fixed image/layout host tests |
| Defined initial state and rollback | Six host XSTATE tests; eight fresh/reused Ring 3 snapshots; `USER_XSTATE_ROLLBACK_OK partial=0,1,2,3 reclaimed=true` in the [memory manifest](evidence/f1.2/payload-memory/manifest.txt) and serial trace |
| Kernel FPU/SIMD policy | [Full gate log](evidence/f1.2/full.txt) includes compilation of the existing soft-float kernel target in validation/normal/release modes; live `CPU_XSTATE_READY` readback records that policy |
| Every enabled payload across preemption/syscall/fault/reuse | Eight processes, 30 phase-relative preemptions, direct/yield syscalls, x87-live #UD, MMX-live #UD, pending #MF, private MXCSR/selectors and exact frame/process reclamation in the memory trace |
| Nonzero FOP/FIP/FDP across those boundaries | **Blocked:** [strict TCG manifest](evidence/f1.2/metadata-tcg/manifest.json) and [serial failure](evidence/f1.2/metadata-tcg/serial.txt); [KVM preflight manifest](evidence/f1.2/metadata-kvm/manifest.json) |

### Executed checks and remaining dependency

- `cargo xtask test`: passed, exit 0, on clean `57131ef`. The full log and
  current-source manifests are retained in the index.
- Strict-feature XSTATE host tests: 6 passed. CPU-backend, metadata-runner,
  CPU-feature and exception host regressions: 14, 4, 8 and 16 passed.
  These include QMP event/byte exhaustion, fragmented/coalesced input, deadline,
  truncated response and socket failure; metadata boot cleanup checks timeout,
  accelerator mismatch, QMP failure and guest failure, including terminate/kill.
- `python3 tools/test_cpu_features.py --lane kernel`: all 21 passed on the same
  clean commit. Actual firmware-limited FXSR/SSE CPU variants are not relabeled
  as passing kernel proofs; the campaign retains the two explicit CPUID samples.
- `cargo xtask reference-check`: matched `genos-q35-tcg-v4`, Rust 1.97.0,
  QEMU 11.1.2 and the pinned firmware digest.
- Strict metadata TCG probe: failed, exit 1. All four immediate restore/save
  snapshots report `loaded=0 loaded_preemptions=0`; FIP/FDP bytes read zero
  instead of their nonzero private values. The observed diagnostics do not show
  an immediate FOP mismatch. Unconditional cleanup reports
  `frames_restored=1 active_restored=1`, followed by `USER_XSTATE_FAILED`.
  This is failure evidence, not qualification of the complete metadata contract.
- Strict metadata KVM probe: failed at preflight, exit 1, with
  `KVM qualification requires Linux x86_64`. The host is Darwin arm64;
  no build, guest run or accelerator fallback occurred.

The first full-gate attempt also remains retained in
[its complete log](evidence/f1.2/full-failed.txt) and failed manifest/serial.
`network-without-http` reached readiness at 29,045 ms, then expired the unchanged
30,000-ms budget before completing its serial challenge while the CPU campaign
was running concurrently. After that campaign finished, the unchanged full gate
passed when run alone; this phase reached readiness at 23,861 ms and completed
at 25,254 ms. No deadline, assertion or test was relaxed for the rerun.

The sole remaining acceptance action is to run the unchanged strict nonzero
FOP/FIP/FDP fixture on a backend preserving those fields, retaining all syscall,
preemption, x87/MMX fault, reuse and cleanup comparisons. Linux x86_64 with a
usable `/dev/kvm` is the existing supported probe route and is unavailable here.
A different backend needs explicit identity and equivalent evidence. Rollback
uses a matched kernel/userspace bundle; the runner changes no application or
storage format. No remote execution or physical-machine result is claimed.

## October 19 AO/AP/AQ merged acceptance and roadmap audit

`cargo xtask test` **passed, exit 0**, on clean merged HEAD
`f89c9bdf630ae45fa2a68bb5b5af8348c737ad3b` after AO-close-f1.2,
AP-close-c1-programs and AQ-close-c1-supervise. The full run used Rust 1.97.0,
QEMU 11.1.2 and the matching `genos-q35-tcg-v4` environment, with the four
declared CPU feature variants for protection probes. It passed on the first
attempt; no test, assertion, marker, deadline or budget was changed or skipped.
No runtime fix was needed. The follow-up changes documentation only; this is
the exact tested implementation commit, not a claim of a subsequent full run.

Results include 646 Rust host tests (24 ABI, 507 kernel, 40 shell, 75 xtask),
storage persistence/recovery/failure and both network variants, standalone SDK
execution, physical allocation rollback, all 52 exact-address CPU protection
probes, normal debug/release command campaigns, serial recovery, all three
session-failure cases, both live session-recovery fixtures and all ten
normal/validation scripting cases. The 16 protection, ten session-recovery
and seven scripting Python harness regressions also pass.

### Checkbox audit

The diff from `1221cb7f6768d884ef46111394706e8b8eba7baf` changes exactly two
roadmap checkboxes from `[ ]` to `[x]`. Both were checked against executable
test assertions and fresh passing results, rather than accepting branch
close-out prose or parser fixtures as runtime evidence:

| Item and every stated criterion | Source tests and fresh evidence |
| --- | --- |
| Three independently built useful programs, launched from storage | `programs::build` exports/builds HEAD, WC and HEX independently and offline; utility host tests exercise useful output and I/O failures. `normal_boot::COMMANDS` launches all three through the actual stored APP/ELF path in debug/release and checks exact output, exit/reap and final frame recovery. |
| Invalid ELF/ABI, every construction failure, stale/wrong-rights handles, cleanup of all intermediate resources | `stored_program` host tests plus `stored_program_probe::run` cover admission, exact executable/lifecycle authority, forgery/cancellation/reuse, capacity, generations, task/slot denial, late startup-copy and handle-publication failure. The memory run checks all ten physical cutoffs for each image, parent readiness, exact frame/process/handle baselines, unpublished rollback and retryable reap copy-out. See the complete [construction matrix](STORED_PROGRAMS.md#construction-failure-matrix). |
| Supervised process groups and service discovery | `service_probe::case` runs independently owned two-member Ring 3 groups through real exit/fault/clean termination, typed endpoint discovery/delegation, wrong/stale recipient denial, revocation and shell replacement. The memory run requires the exact group proof and all 20 two-member physical cutoffs. |
| Restart budgets and recovery-console availability | All eight `restart::tests` and seven `supervision::tests` pass. Real manager/runtime tests enforce bounded retries/backoff and exhaustion. `service_console_probe` requires commands during a storm, after exhaustion and under physical allocation denial. The session allocation-failure fixture separately proves usable allocator-free recovery after shell replacement OOM. |
| Failed service or restart storm must preserve unrelated authority | Real group/runtime probes preserve exact peer identities, endpoint generations, sender/message values and live console capabilities across failure, retries, exhaustion and shell replacement; cleanup rejects late pending work after slot reuse. Host tests also preserve unrelated stream bytes and authority. See the [full supervision checklist](SERVICE_SUPERVISION.md#acceptance-checklist). |

Every criterion has retained local passing evidence, so neither checkbox was
reopened. This supports the documented immutable boot-disk program and fixed
kernel-service contracts, not full explicit-spawn integration, mutable-file
execution, userspace service-management syscalls or broader C1/SEC1 closure.
F1.2 remains unchecked and blocked on nonzero FOP/FIP/FDP qualification; this
default payload-gate pass does not turn its separately failing strict metadata
criterion into a pass.

### Fresh retained local artifacts

Historical branch artifact paths absent from this checkout were not treated as
current evidence. This run's manifests identify clean `f89c9bd`:

- Complete output: `build/ao-ap-aq-merged-full-test.log`, SHA-256
  `afedf944758707cb21ec3002c89b7aa7aae38e210e2bd3b3caee3d667dd54325`.
- Index: `build/ao-ap-aq-merged-evidence-index.json`, SHA-256
  `5d367714f82fe5776a13a0e920083396bae6ddb3f0e595d93c463f86d9c96bc7`.
  It records 94 fresh passed manifests and hashes of retained manifest/log/text
  artifacts. Aggregate manifests are included; this is not 94 independent cases.
  Earlier same-commit component runs are excluded by the first full-run ID.
- Real construction, authority, cleanup, storm and allocation-denial serial:
  `build/validation-evidence/1792437514158083000/serial-memory/`.
- Actual command campaigns:
  `build/normal-evidence/1792438146641061000/normal-debug/` and
  `build/normal-evidence/1792438221110650000/release/`.
- Actual shell failure/OOM and usable recovery:
  `build/session-recovery-evidence/1792438395803184000/{cpu-fault,allocation-failure}/`.
- All ten scripting cases:
  `build/scripting-evidence/1792438433541782000/{normal,validation}/`.

The roadmap summary now agrees with `tools/console_progress.py`: 58/100,
including 41/60 kernel foundations, 6/8 storage, 11/19 applications/terminal and
0/13 console qualification. Stale storage-launch and optional-service notes
were reconciled while their remaining broader criteria stay open. This is local
acceptance; no remote CI or release-level promotion is claimed.


## October 20 BA/BB/BC merged acceptance and roadmap audit

`cargo xtask test` **passed, exit 0**, on clean merged HEAD
`86bb11e0a0b26eb6213c9d873f4803429e0c86b3`, after BA-close-c1-spawn,
BB-close-c2-tools and BC-close-c3-pipes. The first full invocation passed;
no implementation fix, assertion, marker, timeout, budget or test selection was
changed. This follow-up changes documentation only. The tested implementation
uses Rust 1.97.0, QEMU 11.1.2 and `genos-q35-tcg-v4`, with the protection gates'
explicit CPU variants. This is local acceptance, not remote or hardware evidence.

The run passed 680 Rust host tests, storage and both network variants, standalone
SDK execution, physical rollback, all 52 CPU protection probes and 14 group
summaries, normal debug/release commands, recovery and session-failure/recovery,
all ten scripting cases, both 106-step pipeline campaigns and the console
write/fresh-boot readback workflow. Separately, `python3 tools/test_storage_faults.py`
passed on the same clean HEAD: 2,361 independently decoded images, including all
1,560 file-tool cases.

### Skeptical checkbox audit

`git diff c28a542adebd34cfaa9530cecbdcc0d97c5a9218 -- ROADMAP.md` identifies
exactly four newly checked items. Each was audited against actual test assertions
and fresh retained results, rather than treating historical close-out prose or
harness parser fixtures as proof. All four remain checked; no stated criterion
was found without passing local evidence within the documented bounds.

| Newly checked item and every criterion | Tests and fresh local evidence |
| --- | --- |
| C1 capability-explicit spawn: executable reference, arguments, optional environment, working-directory authority, stdin/stdout/stderr, resource budget and complete validation before runnable publication | `native_spawn_tests.rs` exercises owned argument/environment bytes, absent/empty environment, directory rights, all three stream grants, bounds and initial budgets, malformed ELF/ABI, stale/wrong authority and unpublished failure. `spawn_runtime_probe.rs` exercises the actual manager, Ring 3 startup and exclusive grants, exit/fault/kill/parent cleanup, slot/handle/cancellation failures and six independent utility stdin/scoped-file runs. The fresh memory serial requires all five `NATIVE_SPAWN_*` proofs at lines 1557, 1626, 2033, 2053 and 2201, including ten physical cutoffs and exact frame baselines. Continuing resource charges and mutable-file execution remain outside this bounded contract. |
| C2 copy, atomic move/rename, text viewing/editing, diagnostics and real ping/DNS over storage/streams and reviewed network interfaces | `file_tools_tests.rs` exercises actual VFS/StreamPool copy, atomic replace, editing and all-byte sanitized display; `file_tool_command_tests.rs` checks directory confinement and command errors. `storage_tests.rs` runs persistent mutation failure cutoffs; the fresh independent corpus gate checks every recovered snapshot. `normal_boot.rs` drives actual copy/move/edit/readback, memory/storage/network diagnostics, DNS and ICMP commands in both debug and release, including timeout, wrong-ID, reuse and unavailable-network paths. `network_tests.rs` checks real packet admission, while `socket_request_probe.rs` proves exact request authority and cleanup. ABI test ping is still distinct from ICMP. |
| C3 redirection, multi-stage pipelines, defined status and partial-failure cleanup | `pipeline_run_tests.rs` checks all pair/spawn cutoffs and backend errors. `tools/test_pipelines.py` drives real native stages with VFS input/truncate/append, verifies last-stage and individual statuses, fails startup at every position and checks exact frame baselines/no jobs. Independent post-stop decoding verifies saved bytes. Fresh memory lines 1352/1364 additionally prove physical rollback and positive atomic startup. The merged ABI keeps full spawn feature 16/call 63 distinct from pipelines feature 32/call 64. |
| C3 transfers larger than every pipe, slow/early consumers, peer death, blocked cancellation and prompt return without deadlock | Both fresh pipeline campaigns transfer 512 exact bytes through four 32-byte pipes with a one-byte slow consumer, check three-byte early exit, require WAITING neighbors before real exit/UD2 fault, cancel two scheduler-blocked waits and verify terminal child statuses. Every case must then execute a unique prompt command, report no jobs and restore exact frame counters. The harness independently decodes output and rejects missing, forged, reordered or leaking results. |

The active pipeline contract remains one to three native stages, bounded ASCII
syntax and 512-byte VFS files. General job control, whole combined console/reboot
qualification, broader SEC1 authority review and F1.2 metadata qualification
remain unchecked. The roadmap summary now agrees with `tools/console_progress.py`:
62/100 (41/60 foundations, 6/8 storage, 15/19 applications/terminal, 0/13 console
qualification). The frozen checklist text and denominator are unchanged.

### Fresh retained artifacts

Some historical C2/C3 artifact paths cited in component close-outs are absent in
this checkout. They were not accepted as current proof. These fresh records
qualify the merged source and supplement those historical records:

- Full output: `build/ba-bb-bc-merged-audit/full-test.log`, SHA-256
  `769112035035c5316b17cdbe73ff8d6d506e4a7b1b8fa2b2d8e0f1949d79b4e7`.
- Index: `build/ba-bb-bc-merged-audit/evidence-index.json`, SHA-256
  `30b0c6cd6a15e39a26557e0bc8c1c1e09596e1fe49fce33f4d7d9c36a29a5573`.
  It indexes 98 passed manifests (including CPU group summaries and the separate
  storage gate), and hashes 568 retained text/log/fixture artifacts. This is not
  98 independent test cases. Earlier same-HEAD runs are excluded.
- Spawn/pipeline physical and lifecycle proofs:
  `build/validation-evidence/1792461245394074000/serial-memory/`.
- Real file/network commands:
  `build/normal-evidence/1792461631906297000/normal-debug/` and
  `build/normal-evidence/1792461671967116000/release/`.
- Independent storage corpus and its raw-image hashes:
  `build/storage-fault-evidence/1792461054556360000/manifest.json`.
- Both pipeline modes, serial, exact recovered bytes and manifests:
  `build/pipeline-evidence/1792461937853749000/{normal,validation}/`.
- Final persistent workflow:
  `build/console-workflow-evidence/1792462055363146000/`.


## October 20 BD/BE/BF merged acceptance and roadmap audit

`cargo xtask test` **passed, exit 0**, on clean merged HEAD
`dd4a4f01e1ca24c3ed59160109d1a2193664156a`, after BD-close-c3-jobs,
BE-close-c4-exit and BF-close-c4-recovery. This fresh full invocation passed
without implementation fixes or changes to test selection, assertions, markers,
timeouts or budgets. The follow-up commit changes documentation only.

The run passed **711 Rust host tests** (28 ABI, 543 kernel, 56 shell, 84 xtask),
storage and both network modes, independently built SDK execution, memory and
physical rollback, all **52 exact-address CPU protection probes**, normal
debug/release, recovery, session failures/replacement, all ten scripting cases,
both 122-step pipeline modes, all four guest-power cases and the persistent
console workflow. The manifests record clean source, pinned `genos-q35-tcg-v4` with the
protection gates' explicit CPU variants, Rust 1.97.0, QEMU 11.1.2 and firmware
identities. This is local VM acceptance.

### Skeptical checkbox audit

`git diff 1b2a1a41a1d8cea6517fbe36708a8cb0e93ac6db -- ROADMAP.md`
identifies exactly three newly checked items. Every stated criterion was checked
against production implementation/test assertions and real retained passing
artifacts. All three remain checked within their documented bounds; no criterion
was found without retained local evidence. Some historical branch artifact paths cited
by the component close-outs are absent in this checkout. Those paths were not
accepted as evidence; the fresh merged-source records below replace them.

| Item and every criterion | Actual implementation/assertions and retained local evidence |
| --- | --- |
| C4 guest exit and shell/session restart | Shell parser status tests; production restart budget/manager cleanup; normal recovery campaign checks nonzero exit, live child cleanup, fresh shell identity and exact frame baseline. Session fixtures execute actual Ring 3 UD2 and replacement allocation denial, then require usable replacement or independent inspection/export. |
| C4 guest shutdown/reboot, privilege checks and bounded service stopping | `syscall`/power admission tests reject malformed requests; real memory probes require `USER_POWER_AUTHORITY_OK` and `USER_POWER_SERVICES_OK`, covering forged/type/rights/revoked/child/stale authority, three native service groups, exhaustion, discovery withdrawal, pending cancellation and exact frame cleanup. Power campaigns require ordered process/service/device teardown and QMP guest shutdown/reset; reboot independently reads the guest-written challenge after generation-3 restoration. |
| C4 storage draining and explicit failure outcomes | Production `power_drain_*` tests cover healthy/read-only, absent, quarantined/dirty state, final-flush EIO and repeated no-replay cleanup. Platform/device host tests enforce bounded unsupported/unresponsive/reset exhaustion. Native unavailable-storage and final ATA EIO cases require no false acknowledgement, usable recovery status/cat/exact export and no guest power event after failed drain. |
| C4 serial parser, inspection, read-only mount/export independent of shell/graphics | `RecoveryConsole` is created in the UART-only fallback after services stop; native shell-exhaustion/UD2/OOM fixtures enter it with graphics disabled. Recovery campaign requires ordered status/ls/cat, exact file export and atomic read-only media remount; host parser/storage tests cover binary boundaries, namespace, scan/reread errors and cleanup. |
| C4 backup/restore and authorized repair | Production storage tests cover nested/binary/empty complete snapshots, one-use grant cancellation/replay denial, every read/publication cutoff and generation/namespace exhaustion. Four native transfer campaigns retain complete checksummed backups, exact decoded bytes, restore/repair generation changes, fresh physical read-only-policy admission and independent post-stop selected snapshots. Ordinary mutation remains sealed; restore requires existing valid GFS2 media. |
| C4 failed shell, optional service and damaged configuration return to usable state | Actual UD2/exhaustion/allocation-denial campaigns; service group/console probes require exit/fault/storm isolation, surviving peer authority, live commands and reclamation. Both scripting modes test malformed, unreadable and runtime-failing startup files, then demand fresh nonce and pwd commands. |
| C4 unavailable device, failed flush and interrupted recovery return to usable state | Absent storage/NIC and final ATA flush EIO campaigns require usable shell/inspection and denied writes. Interrupted restore/repair require unknown-outcome status, retained exact bytes, fresh grant/retry/remount and independently decoded post-stop snapshot. Host termination during partial upload boots the same media again and verifies the complete original source. No hot-removal or physical power-loss claim. |

The merged ABI preserves interruption at call 65/feature 64 and power at
call 66/feature 128. Full C3 job control, F1.2 metadata qualification, C5 stability,
remote qualification and physical hardware remain open. `tools/console_progress.py`
reports **65/100**: 41/60 foundations, 6/8 storage, 18/19 applications/terminal,
0/13 console qualification. Frozen criterion wording and denominator are unchanged.

### Fresh retained artifacts

- Complete output: `build/bd-be-bf-fresh-audit/full-test.log`, SHA-256
  `89a9c400017477e80556b690084cd66ffcb1f4e7066c836ce49131bff661a266`.
- Artifact index: `build/bd-be-bf-fresh-audit/evidence-index.json`, SHA-256
  `fb1b30c8986dca1141fe187106d01f8e36a23f12e3cbab1b8fd3c021141c5dc1`. It indexes 105 passed manifests
  including aggregate CPU summaries, and hashes 488 files;
  these are not 105 independent cases. Earlier same-HEAD runs are excluded.
- Native authority/service cleanup and memory: `build/validation-evidence/1792483799859777000/serial-memory/`.
- Optional-service failure/storm and live console: `build/validation-evidence/1792483590109108000/serial/`.
- Exit/restart exhaustion, inspection/export/read-only remount: `build/normal-evidence/1792484279387919000/recovery/`.
- Failed shell/device/flush: `build/session-failure-evidence/1792484316860356000/ShellFault/`, `build/session-failure-evidence/1792484320795494000/MissingDisk/`, `build/session-failure-evidence/1792484325426788000/FailedFlush/`.
- UD2 and replacement allocation failure: `build/session-recovery-evidence/1792484353992090000/{cpu-fault,allocation-failure}/`.
- Recovery transfers/interruption: `build/recovery-transfer-evidence/1792484331379861000/{roundtrip,failed-flush,failed-repair,host-stop}/`.
- Damaged startup files: `build/scripting-evidence/1792484388650404000/{normal,validation}/{syntax,unreadable,startup-runtime}/`.
- Native pipeline interruption: `build/pipeline-evidence/1792484521247932000/{normal,validation}/`.
- Ordered shutdown/reboot/storage failures: `build/power-evidence/1792484666859034000/{shutdown,reboot,unavailable,failed-flush}/`.

Only passed manifests with their actual serial/QMP/hash evidence count. Binary
media are disposable; retained text evidence is Git-ignored and local to this checkout.

The documentation follow-up passed `git diff --check`, all 196 local links and
anchors in the four edited files, and the frozen checklist counter. All 488
indexed file hashes and 343 manifest-provided retained-artifact hashes matched.
Five complete serial backup captures decoded with valid checksums and exact
entry bounds, including the host-stop restart capture.

## October 20 BJ/BK/BL merged acceptance and roadmap audit

The complete `cargo xtask test` passed with exit status **0** on clean merged
`99df53f291f0a4b69dbf1b29a3d1ff30ab71a1e8`, branch
`roadmap/codex-2026-10-14`. The tree was clean before and after the command.
No failure, implementation fix, retry, skipped test or weakened assertion was
needed. Only documentation changed after this run.

Tracked evidence survives build cleanup:

- [Complete command output](evidence/bj-bk-bl/full-test.txt), SHA-256
  `a1a0ed9001ffd66ec9d43167aca281df7d0ed295787f46a2383bc9327f7aa40f`.
- [Run summary and fresh local manifest index](evidence/bj-bk-bl/full-test.json).
  The index identifies 106 passed manifests, including aggregate records; these
  are not 106 independent tests. Its `build/` paths identify disposable local
  raw artifacts; the index does not preserve those artifacts by itself.
- [F5 retained-evidence replay and harness output](evidence/bj-bk-bl/f5-audit.txt):
  `F5_EVIDENCE_OK cases=23`, ten retention regressions and ten guard-harness
  regressions all passed. The underlying F5 raw artifacts are already tracked
  under [evidence/f5/](evidence/f5/).

The full run passed **764 Rust host tests**, **71 Python harness tests**, all
**52 exact-address CPU protection probes** across four feature profiles, storage
and network smoke, external SDK/Ring 3 boot, memory/sharing/rollback, normal debug
and release boots, recovery/failure/transfer, both session-recovery cases, ten
scripting VM cases, both pipeline modes, all four power cases and the final
console workflow. Local TCG evidence does not qualify physical hardware or SMP.

### Skeptical checkbox audit

`git diff e9f25fded9ac1624acf107a7380d4723a1503170 -- ROADMAP.md`
contains exactly one newly checked item, **F5.1**. Every criterion in its text
has retained passing tests and remains checked within the declared one-BSP
and terminal-emergency policy. No checkbox downgrade was needed.

| F5.1 criterion | Implementation and retained passing test evidence |
| --- | --- |
| Guard all interrupt-shared state | The [entry-reachable state inventory](IRQ_GUARDS.md#acceptance-checklist-and-state-audit) maps each current object to its owner/exclusion. Actual IRQ callbacks enter `with_irq_context`; process/input/clock borrow under masking, and IRQ entry to memory/network/storage is refused. Ten guard cases, pending keyboard/input and allocator cases, six emergency/TSS cases and four startup-admission cases retain serial/QMP proofs. New sharing operations use the existing masked Memory adapter. |
| Assert permitted execution context | Seven passing `execution_state` host tests exercise every rank's IF/IRQ policy, nested IRQ denial and interrupted-owner preservation. Actual PIT callbacks request forbidden network/storage/memory access and must refuse before borrowing; their raw logs and fixture patches are tracked. |
| Assert lock order in debug/validation builds | Host tests exercise all 36 rank pairs, full six-rank capacity, unwind and reuse. Real Clock → Network and Clock → Process inversions refuse before the callback. Checks are unconditional, so validation and release use the same admission policy. |
| No handler waits on an interrupted holder | `ExecutionState`, `ScopedCell` and `ContextSlot` make one compare/exchange attempt and refuse reentry. Live-QMP input/allocator fixtures prove deferred delivery across a held borrow and exactly one event after release. Cleanup tests preserve outer ownership and restore frame baselines; emergency entry deliberately halts without borrowing ordinary Rust state. |

The [criterion-to-artifact map](IRQ_GUARDS.md#october-20-retained-close-out)
names the actual manifests for each proof. Replay checks raw-file hashes,
fixture/profile/source identities, serial validators and live QMP observations;
the current full gate independently reruns the host policies. Retained specialized
fixtures predate the merge; their interrupt-entry, scope, cell, slot and input
implementations are unchanged by this batch. F5.4's separate cancellation proof
is the 23rd replayed case and does not close its remaining adversarial schedules.

The frozen checklist counter reports **67/100** (43/60 foundations, 6/8 storage,
18/19 applications/terminal, 0/13 console qualification), versus **66/100** at
the supplied base. Criterion wording and denominator are unchanged. F1.2's
strict nonzero x87 metadata qualification remains blocked; F3.1/F3.2 still need
dynamic-driver/device retirement work, and F5.2–F5.4 remain partial. Roadmap
summary text now reflects bounded sharing/current-consumer auditing and marks
the earlier F5.1 evidence reopening as historical.

The documentation follow-up passed `git diff --check`, repository Markdown link
validation, all 75 local anchors in the four edited Markdown files, the frozen
checklist counter and verification of all 106 indexed manifest hashes/statuses
plus both tracked output hashes.

### October 21 F3 dynamic TX adoption and terminal retirement

Clean implementation `bdc2a8c13bcd85ca01139623cb8188afadedf9d9` adopts one
order-0 VirtIO TX grant with a lifetime device pin. Terminal reset readback
precedes descriptor unlink, exact-token retirement, scrub and release; timeout,
FAILED and late zero retain the allocation. The CPU-only token fits outside all
hardware queue extents without increasing the 4096-byte queue or use-table budgets.

[Retained evidence](evidence/f3-device/README.md) includes 613 passing kernel host
cases, focused driver/grant tests and seventeen compile-fail examples, four pinned
strict-provenance Miri cases, strict Clippy, matching scoped unsafe inventory,
memory rollback and all four native power cases. Actual shutdown/reboot require
reset/reclamation before network stop plus native QMP guest events. HTTP-enabled
network execution passed; the complete network gate missed its no-HTTP deadline.

Neither full `cargo xtask test` run passed: unchanged no-NIC 30-second serial-input
and 60-second serial deadlines expired. Untouched `9c0bdae` also missed the
30-second serial-input deadline mid-challenge. Its two network comparisons failed
earlier with closed host channels, so no identical no-HTTP baseline failure or
complete network-gate pass is claimed. Exact commits, clean-tree checks, hashes,
serials and failure manifests remain retained. Tests/budgets were not weakened.
Commits are retained under the requested unrelated-environmental-failure exception.

The [criterion checklist](FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence)
now closes F3.1 for its current-profile owner/sharing/pinned-buffer and driver-adoption
criteria. F3.2 stays partial for device isolation, translation policy and broader
driver retirement. Physical quiescence/cache/bus qualification is blocked on an
unavailable named x86_64 machine/device. AP admission remains disabled; no SMP,
physical device or hostile-DMA containment result is inferred.

## October 21 CD/CE/CF merged acceptance and roadmap audit

Full `cargo xtask test` **passed (exit 0)** on clean merged
`b5f733f6a7a03f64fc03abd56d47a0b617fdc19d` (use the exact source identity in
[the result manifest](evidence/cd-ce-cf/result.json)). The retained
[complete command output](evidence/cd-ce-cf/full-suite.txt),
[validation manifests](evidence/cd-ce-cf/validation-manifests.json),
[188 protection-case manifests](evidence/cd-ce-cf/protection-manifests.txt) and
[memory serial](evidence/cd-ce-cf/memory-serial.txt) record the unchanged gates.
This includes 624 kernel host tests, growth-provider checks, 103 xtask tests,
network with/without HTTP, SDK execution, all allocation cutoffs, four CPU feature
profiles, normal debug/release/recovery boots, session recovery, both scripting
and pipeline modes, console modes, all four power cases and the final console
workflow. Earlier failed branch runs remain historical evidence. No test,
assertion, profile or deadline was weakened or skipped.

The skeptical audit compared every checkbox newly checked since
`9c0bdae8d25a610621cd31ca924b125e1d61998d`. Exactly three changed:

| Item | Decision and retained criterion evidence |
| --- | --- |
| F3.1 | Keep checked. `frame_grant` tests exercise sealed owner/allocation identity, stale/foreign/address-only denial, CPU sharing and exclusive pins. Cross-root imports exercise readonly authority, quotas, rollback and revocation. `network_device` tests exercise the actual dynamic TX consumer, timeout, reset and reclamation. The [retained F3 manifest](evidence/f3-device/result.json), [host/compile-fail results](evidence/f3-device/targeted.txt), Miri, real [memory](evidence/f3-device/memory-serial.txt) and [shutdown](evidence/f3-device/power/shutdown/serial.txt) proofs cover the literal criterion; archived hashes match. |
| F5.3 | Keep checked. Production `cpu_local`/`cpu::BSP` and architecture companion own current process, paging, scheduler and interrupt/entry state. Retained [128-context proof](evidence/f5/context/context/manifest.json), [retirement](evidence/f5/retirement/cancellation/manifest.json), entry/table refusals and [four-vCPU BSP admission](evidence/f5/quad/manifest.json) exercise publication, CR3 retirement, cleared return pointers, reclamation and exactly one active CPU. The [caller/criterion map](CPU_LOCAL.md#f53-and-f54-acceptance-checklists) identifies each interface. |
| F5.4 | Revert to unchecked, Partial. Allocation, context and request-cancellation schedules have retained passing evidence. The retained device schedule tests the historical permanent TX claim. Current merged production instead releases a dynamic pinned TX page after reset. The merged targeted rerun passed, but its raw records were discarded, as recorded in [CE merge validation](CPU_LOCAL.md#october-21-ce-merge-validation). Missing: retained combined delayed/nested completion/reset serial and QMP records, fixture and identity hashes proving forward progress, ownership and exact dynamic-page reclamation. Separate F3 power/reset tests and the full suite do not exercise that combined schedule. |

The audit also found an evidence-replay merge conflict: CF expanded the live
table suite from three to eight cases, while the F5 historical archive still
contains its original three. Commit `56756b9` separates the immutable historical
required inventory from supported live cases. All eight live cases remain
supported/tested; no proof validation is bypassed. A regression replays the entire
tracked archive. All **35 retained F5 proofs** replay; all **364 Python tests**
pass ([output](evidence/cd-ce-cf/python-tests.txt)). Kernel/runtime source is
unchanged after the full run; subsequent changes concern replay and documentation.

The pre-batch checklist was 68/100. Keeping F3.1 and F5.3 and reverting F5.4 leaves
**70/100**, including **46/60** foundations; `console_progress.py` verifies the
frozen criterion text and count. F4 items stay unchecked pending their complete
criterion close-out review, but their earlier full-suite deadline blocker is now
resolved. This audit does not promote additional unchecked criteria.


## October 26 CM/CN/CO merged acceptance and two-base audit

The [skeptical criterion audit](MERGED_CM_CN_CO_AUDIT.md) covers every roadmap
checkbox newly checked since `956acde` and since `9c0bdae`: two and nine items
respectively. All retain actual local criterion evidence; none was reopened.
N2 and SEC1/SEC2 remain Partial. The frozen console checklist is 74/100.

**Full merged-source acceptance remains red.** Locked full attempts on clean
`50226cd` failed at serial-input timing and then the network HTTP gate; the
required unchanged network replay also failed. A final locked full attempt on
clean audit-only `207ad17` passed host gates, creation and remount, then expired
at serial input: ready at 29,641 ms, challenge issued, incomplete response at
the unchanged 30,000-ms deadline. Load at inspection was 12.67 / 13.13 / 12.19.
The [run index](evidence/merged-cm-cn-co/index.json) retains outputs, actual raw
failures and exact source identities. An earlier unchanged full retry passed
serial input in 27,392 ms; this is not an uninterrupted full-suite pass. No
assertion, case or deadline was weakened and no functional cause was established.

## October 26 H-VM modern TCG profile close-out

Clean unchanged `a6693a35b4997a801cf7fb7849e13616a2f458d7` passed
`~/.genos-codex/fulltest` (`cargo xtask test`), including 730 kernel and 106
build-tool host tests, the existing VM regression suites and all five isolated
modern VirtIO cases. The [result](evidence/hvm/full-a6693a3/result.json) records
6,864.87 seconds including a rounded 3,775-second lock wait; the
[full output](evidence/hvm/full-a6693a3/fulltest.txt) and
[nine-criterion hashed evidence map](evidence/hvm/closeout-index.json) are retained.
The [profile contract](VIRTIO_PROFILE.md) links actual block/console/network I/O,
restart/removal, startup refusal, legacy labels, negative/exhaustion/cleanup
fixtures and strict normal/validation/H-VM production kernel Clippy results.
This closes H-VM's bounded trusted, coherent, single-CPU TCG profile with local
evidence. Physical/hotplug/general DMA gates and remote integration remain separate.
