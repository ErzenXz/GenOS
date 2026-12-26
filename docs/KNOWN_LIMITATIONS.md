# GenOS current limitations

**December 2026 console profile; exact foundation source and evidence are recorded in [VERIFICATION.md](VERIFICATION.md). Level: Experimental.**
This is the current register, not a cumulative historical audit. The
[previous register](history/2026-09-08-limitations-before-refresh.md) preserves older
wording that described already-replaced implementations. Research and planned fixes
below do not mean those fixes have been implemented.

The [roadmap](../ROADMAP.md) owns dependencies and acceptance criteria. The
[verification record](VERIFICATION.md) owns reported results and exact commits.
Neither test counts nor an implemented mechanism establish a stable or hardened OS.

## Release and supported configuration

The [offline candidate](CONSOLE_RELEASE.md) excludes the NIC attached by interactive developer runs. The demonstrated environment is a single active kernel CPU in the x86_64
QEMU/UEFI reference setup. Normal debug/release images, selected CPU feature/fault
cases and one/four-vCPU BSP admission have local evidence. There is no supported
physical-machine matrix, complete untrusted-workload threat model, stable ABI/storage
support period or qualified daily-use release.

A reliable local-console milestone is the next product target. General Internet
operation, secrets, hostile applications/devices and automatic updates need additional
security qualification. Do not infer them from local boot or plaintext test traffic.

## Evidence and integration

The implementation record reports host tests, Python evidence checks, parser CLI
and mutation runs, and scoped storage/network/memory/CPU/BSP suites. Exact source,
totals, failures and successful reruns belong in [VERIFICATION.md](VERIFICATION.md).
Those are scoped local results. The VM candidate now has pinned arguments and an
exact tool/firmware preflight; independent reproduction remains missing.
See the [CI policy](CI_POLICY.md) for the required checks. Policy alone
cannot demonstrate that the candidate passed them.
The four strict CPU/IRET probes now pass on an explicit KVM CPU variant;
the frozen TCG limitations remain. Publication is not a passing release.

The audited 1000 fresh release boots passed on their recorded source/profile.
Earlier bounded campaigns cover [19 fuzz targets](../tools/coverage-fuzz/README.md). Complete operation and fault matrices,
sustained qualification and independent reference reproduction remain open. A pinned
Miri run on selected pure Rust modules and a bounded
ownership model have scoped local evidence; neither covers the whole kernel or
unbounded execution. The configured 300-minute repeated-boot job is
not a completed run and cannot establish the proposed 24/72-hour soak durations.
The separate local [10,000-cycle lifecycle workload](LIFECYCLE_QUALIFICATION.md)
passed with exact reclamation, but uses one serial child in a debug validation
image and does not supply sustained mixed memory/IPC/I/O pressure.
**Roadmap:** F0, F6, F7, C5, Stage 10.

## CPU state, boot and memory protection

Normalized exception entry, deliberate user fault termination/kernel halt, emergency
stacks, an IDT protected by the CPU, NX/WP, optional SMEP/SMAP and a kernel-owned boot
stack are implemented. The former bare catch-all entry and firmware-stack overflow
are not the current design.

BootInfo/map admission now rejects oversized/truncated, overflowing, overlapping
maps and unretained kernel/boot/initrd ranges; unknown/runtime memory stays reserved.
It still trusts an accessible typed handoff. The [kernel ELF loader](KERNEL_ELF.md)
now validates a bounded immutable load plan before allocation/copy. The
[F1.1 campaign](F11_BOOT_HANDOFF.md) qualifies bounded map growth, stale-key
retry/exhaustion and retained-page allocation rollback on the named reference
firmware. Initrd slices have an explicit size bound; framebuffers require full
device-map coverage. Other firmware and hostile handoffs remain outside that proof.

The reference now eagerly preserves x87/MMX/SSE state in a private 512-byte
process image and initializes clean state on reuse. OSXSAVE/PKE are disabled;
kernel Rust remains soft-float. The [CPU contract](CPU_STATE.md) records real
preemption/syscall/fault/reuse evidence and its limits. It does not establish
nonzero TLS/debugger APIs or support for arbitrary physical CPUs/ISA combinations.
DS/ES/FS/GS selectors are now private; flat descriptors, null LDTR and disabled
FSGSBASE keep bases zero, and boot resets inherited base/debug/fast-entry state.
Pending unmasked x87 state and user/kernel #MF have local proofs. The strict
user/kernel #XM fixtures fail on pinned QEMU TCG: MXCSR records an unmasked
invalid operation, but DIVSS returns without a trap. SIMD exception delivery
and containment have scoped KVM evidence; the retained TCG failures remain
in [VERIFICATION.md](VERIFICATION.md).
This is a bounded policy, not exhaustive FP/flag or larger-feature qualification.

Seven stacks now have fourteen inaccessible page guards and measured usage; all
guards and a multipage Rust frame have real CPU fault probes. See
[KERNEL_STACKS.md](KERNEL_STACKS.md). All twenty-one current CPU admission/ISA/reset
cases have passing isolated evidence; one WRPKRU campaign attempt failed its
fault-before-peer-exit requirement, then passed unchanged in isolation. Two
physically absent-feature variants fail in the firmware
before GenOS entry and remain unsupported. A bounded
[entry guard and native return policy](FAULT_CONTAINMENT.md) now halt nested
entries/#DF before Rust and deny unsupported return flags. Their dedicated VM
qualification is tracked in [VERIFICATION.md](VERIFICATION.md). Pinned TCG
leaves NMI blocked after failed IRET and faults on noncanonical return RIP after
entering the target context; these remain strict F1.4 gaps. General NMI or
machine-check recovery, arbitrary event storms and broader physical CPU
qualification remain open. Retained
reference-profile aliases now obey the physical permission policy; DMA/device
and arbitrary firmware mappings have no comparable qualification.
**Roadmap:** F1, F2.

## Memory ownership and concurrency

The bitmap allocator represents up to 8 GiB of managed usable frames in 64 ranges.
Current paths zero before granting, scrub before reuse, reject selected invalid or
duplicate releases and roll back tested construction failures. Runtime grants are
order-0 only, with no adjacency promise; combined metadata measures 526,608 bytes.
Four global kernel-buffer CPU leases/device pins block release until exact-token
retirement. Four separately bounded read-only NX user imports now bind source
allocation and borrower-root identity, charge borrower quotas, and revoke before
creator reuse. There is no userspace sharing syscall or writable sharing.
Dynamic-driver adoption, real device quiescence and IOMMU isolation remain open.
Allocator accesses use scoped local IRQ masking. `mem` reports real managed-frame
counters.

The [grant ledger](FRAME_GRANTS.md) now checks owner/allocation identity, rejects
stale grants and implicit user aliases, pins mapped user frames, and validates
inactive-root teardown before unlink/scrub/reuse. It bounds live dynamic allocations
to 8192 pages (32 MiB including tables), separately from the bitmap's 8-GiB address
coverage. Each non-kernel owner has a 64-charge quota including page tables and imports, with
256 ledger slots withheld from user admission. Bounded denial and independent-owner
progress have host and VM evidence. The ledger uses at most 328,000 bytes and
bounded linear scans; worst-case IRQ latency is not qualified. Arbitrarily corrupted
page-table topology is outside the safe construction contract.

Sharing, device/DMA pins, raw kernel-reference retirement and contiguous allocation
remain incomplete. Physical release still depends on caller obligations for raw
references and device use outside the scoped grant/mapper contract.
`/MEMORY.STATUS` now provides an immutable snapshot for each read-only open handle;
partial reads and metadata retain that captured version until close/revocation.

Other process, address-space, scheduler, runtime and device state still needs a full
ownership/context audit. Local IRQ masking does not protect NMIs or other CPUs.
One [BSP runtime record and owned scheduler companion](CPU_LOCAL.md#bsp-runtime-record)
group the scoped Rust CPU-local objects. A permanent architecture companion now
groups tables/stacks and audited entry/return state; finite pending-PIT, real
VirtIO completion/cancellation/reset and cleanup schedules have retained local
evidence. Complete masked-duration/mixed-workload latency budgets, wider
lock-order coverage and acknowledged cross-CPU TLB retirement remain open;
SMP remains disabled. **Roadmap:** F3, F5, H-SMP.

## Module and unsafe-code review

Endpoint authority, pathname rules, native saved CPU frames/return checks and
bounded round-robin scheduling and whole-image native ELF admission now have
production modules with executable host tests. Native admission precedes root
allocation; paging, stack construction and process publication remain coordinated
in userspace. The [current-process slot](CPU_LOCAL.md) bounds entry borrows and
rejects reentry; it does not synchronize other CPUs or complete the global audit.
Much process/loader/syscall/lifecycle coordination remains in
`kernel/src/userspace.rs`, and other shared globals need decomposition. Presentation
now uses neutral text/geometry types and a dependency checker, and the generated
[lexical inventory](unsafe-inventory.json)
records a baseline of unsafe/assembly sites and source context. The [per-site review](F4_UNSAFE_REVIEW.md) requires a refresh when callers change. It is not a
caller-invariant audit, Rust soundness proof or measure of relative OS safety.
**Roadmap:** F4.

## Application and terminal platform

ABI 19, Ring 3, typed handles, exact request identities and cleanup are real mechanisms.
The SDK can build an external small ELF and execute it through a test image. The shell
is readable in normal mode, has bounded help and serial clearing, and supports the
commands in [TERMINAL.md](TERMINAL.md). Guest `exit [CODE]` replaces the shell within
a three-attempt boot-local budget and stops its owned jobs. Exhaustion or failed
replacement enters independent read-only inspection; native UD2 and replacement
allocation-failure fixtures retain usable commands. The [ordered power path](GUEST_POWER.md)
adds supervisor-authorized shutdown/reboot, bounded service/device stopping and
final storage drain on the reference Q35/ICH9 VM. Other platforms remain unsupported.

The shell launches arbitrary immutable installed APP names with one path argument;
see the [C2 acceptance scope and evidence](TERMINAL.md#c2-command-execution-acceptance-checklist).
The general application/console platform still lacks mutable-storage ELF loading,
stable SDK compatibility, broader terminal encoding/escape coverage, general
job groups and application terminal-mode delegation. The independent
[recovery console](SERIAL_RECOVERY.md) provides bounded backup, restore and repair. Bounded arguments/environment, explicit stdio, owned heap growth, streams,
service discovery/supervision and [native pipelines/redirection](PIPELINES.md) have
separate implemented scopes; they do not establish a general application platform.
The [native interruption slice](JOBS.md#native-foreground-interruption) now accepts
Ctrl-C independently of input waits and reclaims the current native pipeline;
the normal shell has two [background slots](JOBS.md#normal-shell-background-pipelines).
Paused jobs keep their resources. Timeouts retain records and completed jobs still need collection. Guest evidence for concurrent pipelines and delegated mode restoration remains open.
The [bounded scripting language](SCRIPTING.md) now executes `source`, optional
startup/cwd configuration and path/line error recovery. Scripts exclude native
launch, recursive sourcing, session exit and pipeline/redirection syntax.

There are nine managed asynchronous process slots including the shell. Each process
has 32 unified handle slots, with four file and four socket handles. The
[child-record quota](CONSOLE_WORKFLOW.md#actual-quotas) is selectable from zero
to eight per owner; backing arrays and other quotas remain fixed. There is one
published endpoint per process and small fixed message/queue budgets. The current
scheduler does not establish fairness/priority behavior for broad workloads, quotas,
priority inversion or multicore scaling. Full POSIX, fork and dynamic linking are
possible later design choices, not requirements to copy another OS. **Roadmap:** C1–C5.

At the C2 close-out source `cf141aa`, the linked validation shell uses
32,742 of its 32,768 executable bytes (26 bytes spare) under its size-optimized
build. The C3 scripting close-out uses static PIC/LTO shell packaging and retains
30,408 RX / 1,744 RW bytes with all probes; see the pinned compiler/layout
constraints in [SCRIPTING.md](SCRIPTING.md#build-placement-compatibility-and-rollback). Further validation growth needs shared or separate test programs within
explicit image budgets. Clippy alone does not
establish that an executable fits; actual linking remains required.

## Storage integrity and scale

Current persistence uses two bounded GFS2 snapshots on the ATA/MBR reference path,
with inspection, repair and read-only recovery. The reference VFS allows 32 nodes,
64-byte paths and 1 MiB files sharing 2 MiB. The separate [session volume](STORAGE.md#session-volume)
supports 1,024 entries and 1 MiB files in a 2 MiB pool. The serial
protocol supports both v3 and v4, including external payloads. Full-size guest
transfer, interrupted conversion and recovery still need candidate runs.
Keep a [raw backup](CONSOLE_RELEASE.md#compatibility-and-recovery).
Persistent directory growth, owner budgets and full guest fault coverage remain open.

The uncertain final-commit outcome is now reproduced and contained: a device
failure quarantines the volume, discards cached writes, restores the last
acknowledged RAM view and requires remount before further writes. Remount may find
the old or new complete generation after an unacknowledged write. There is no live
reconciliation. Snapshot application is transactional even on a late invalid entry
or full VFS. See the [storage contract](STORAGE.md).

The test disk model distinguishes QEMU termination from physical loss of volatile
caches. A 606-image fault corpus covers before/after failures at all 44 commit
operations, reordered/partial flushes, silent sector loss, either/both slot
corruption, exhaustion and second repair failures. Each actual production-seam
recovery image is independently decoded. Honest flush completion and no unrelated
sector damage are assumptions; physical ATA power loss, format growth,
backup/export and interrupted migration still require qualification.
**Roadmap:** S1, S2, C4, C5.

## Networking and devices

Modern VirtIO/MSI-X, IPv4/DHCP/ICMP/DNS A/AAAA queries over IPv4, bounded TCP clients/concurrent passive
streams, socket waits, and selected loss/reordering/congestion tests exist. Four
passive slots are global, with a two-slot per-owner limit; socket send/receive queues
are 128 bytes. IPv6 includes SLAAC, DAD, router echo,
bounded kernel UDP and selected ICMP error handling independent of DHCPv4.

Missing work includes general longer-lived streams and larger flight/windows,
broader retransmission/persist/reset behavior, fairness across process owners,
readiness sets, complete device reset/quiescence and fault handling, and reproducible
performance budgets. One optional UDP6 application socket path exists, with no TCP6,
listener or dual bind. IPv6-only guest qualification, general address selection,
full neighbor unreachability detection and general PMTU handling remain incomplete.
No TLS, production Internet profile or secure-network claim exists. **Roadmap:**
5.4E, 5.5, SEC1–SEC3, H-DMA.

## Hardware, trust and later products

There is no qualified physical NVMe/xHCI/APIC platform, full ACPI power policy,
SMP, IOMMU containment, general hotplug, suspend/resume, battery/thermal support,
Wi-Fi or audio platform. Existing legacy devices remain explicit development/recovery
paths; the [modern device fixtures](VIRTIO_PROFILE.md) do not replace the normal ATA disk.

User/service identity, filesystem ownership/permissions beyond the current coarse
policy, attenuated delegation, reviewed trust/time/TLS, guest package/update
activation, key provisioning and security maintenance are future gates.
The [offline verifier and A/B store](TRUSTED_UPDATES.md) run on the host. An optional
UEFI handoff selects between two exported images and checks hashes, not signatures;
it trusts the ESP owner and has no guest run yet. A compromised
process must not gain unrelated resources merely through a global pathname or PID.
The [bounded threat model and authority audit](SECURITY.md) now record current
ambient file/socket/endpoint authority and a deferred socket request-binding fix.
CPU-seeded ChaCha20 entropy exists with fallible seed/reseed and health checks;
the reference CPU has no random instruction source. Consumer migration, physical
source qualification and independent integration review remain open. This does
not establish sensitive-data readiness.

A compositor, GPU platform, graphical applications and accessibility/UI qualification
remain deferred. They do not gate a console-only product, but graphics may not bypass
the application, authority, storage and recovery contracts. **Roadmap:** Stages 6–10.

## Performance and updating this register

There are scoped scheduler/context and validation-boot measurements, not a complete
normal-console latency, memory, throughput or hardware comparison. Record exact
workloads, raw samples, spread and feature differences before making comparative claims.

Update this register with each changed public contract. Remove a gap only with its
implementation and scoped evidence; distinguish confirmed failures from audit inferences,
configured tests from executed tests, and local results from integrated releases.
