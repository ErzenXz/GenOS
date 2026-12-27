# GenOS roadmap

## Console release dashboard

**27 December 2026 · Experimental · Working branch**

The finish line for this plan is **R3, a stable GenOS console on one
x86-64 reference VM**. The target machine has 512 MiB of RAM, one admitted
CPU, UEFI, a serial terminal and the GenOS data disk. Graphics, everyday
physical hardware and public network services have separate release gates.

**Where we are** — Two capabilities have earlier guest evidence, three
capabilities pass host checks, two milestones have open engineering work
and three release milestones remain. None of R1, R2 or R3 is signed off.
A host check exercises code without starting a guest. Earlier guest results
belong to the revisions that produced them. The rows differ in effort, so
a count of implemented features would overstate release readiness.

| Milestone | Current evidence | What closes it on the release candidate |
| --- | --- | --- |
| 01 · Kernel integrity | Partial | Close F0–F7, including exceptional returns, permission rollback, frame reuse, interrupt budgets and independent build evidence. See [verification](docs/VERIFICATION.md). |
| 02 · Interactive shell | Earlier guest | Repeat command editing, path navigation, file changes and shell replacement with the [console workflow](docs/CONSOLE_WORKFLOW.md). |
| 03 · Native apps | Earlier guest | Sustain the shell plus eight owned native children, enforce admission limits and reclaim their resources. See [C5](#c5--stable-console-reference-acceptance). |
| 04 · Pipes and scripts | Host passed | Two background pipelines, foreground delegation and whole-pipeline cancellation pass host checks. Verify concurrent cancellation, redirected bytes and script interaction in a guest. See [pipelines](docs/PIPELINES.md) and [scripts](docs/SCRIPTING.md). |
| 05 · Persistent 1 MiB files | Host passed | Kernel tests cover 2 MiB total, exact remount, partial writes, interruption and corrupt-page fallback. Confirm a full file through Ring 3, power cycle, then compare independently. See [storage](docs/STORAGE.md). |
| 06 · Process controls | Host passed | The normal shell builds with batch controls and bounded waits. Verify live, paused, exited, faulted and replaced sessions, timeout retention and cleanup through the terminal. See [commands](docs/TERMINAL.md). |
| 07 · Storage recovery and growth | Partial | Full-volume serial backup, restore and v3-to-v4 migration pass host checks. Run them in a guest, finish durable owner budgets and namespace growth, and complete S1/S2 failure and latency checks. |
| 08 · Integrated preview | Open | The dependent changes are merged on a local branch. Pass the guest and remote checks on the combined revision and publish one reproducible image. R2 requires R1, S1/S2 and C1–C4. |
| 09 · Sustained operation | Open | Qualify the candidate under C5 with 1,000 fresh boots, 10,000 lifecycle cycles, a 72-hour mixed workload and the independent storage fault matrix. |
| 10 · Stable console | Open | Review resource baselines and latency budgets, resolve unexplained failures, reproduce on an independent clean host and publish the supported profile and recovery instructions. |

**Current verification** — The December 27 integration combines ten
engineering branches. Recovery, console, pipeline, scripting, power, VirtIO,
network, protection and release boots pass on the pinned reference environment,
after fixes for the defects those boots found. The
[reference record](docs/VERIFICATION.md#december-27-reference-boots) lists every
result, failure and commit. Fault containment passes 38 of 43 cases on QEMU
11.2.0: two repeat known TCG failures and three have not run. The
[host record](docs/VERIFICATION.md#december-27-eaek-merged-host-qualification)
covers the merge.

**Next engineering priority** — Declare a v2 latency budget, run the three
remaining containment cases, then close namespace growth and durable owner
budgets. Retain failures and exact revision IDs when updating the evidence below.

The detailed F, S and C criteria below remain the release checklist. Older
execution records and the [previous roadmap](docs/history/2026-09-08-roadmap-before-refresh.md)
preserve the scope of earlier results.

## Status language

- **Implemented, local evidence:** the named behavior has code and a retained local proof.
- **Integrated:** the exact change is merged and its required remote checks passed.
- **Partial:** a bounded slice exists; remaining criteria are listed explicitly.
- **Planned:** required implementation or evidence is missing.
- **Blocked:** a named dependency or external permission prevents progress on that item.
- **Deferred:** outside the current target; not a hidden release prerequisite.

`[x]` below records only the scoped implementation/evidence stated beside it.
It does not close its containing gate, establish remote CI enforcement, or raise
the release level. An untested or unpublished requirement stays `[ ]`. Test counts,
markers, architecture names and programming languages are not safety certifications.

## Target and release sequence

| Milestone | Required result | Scope |
| --- | --- | --- |
| **R1 — Verified kernel reference** | F0–F7 and applicable S1 failure-semantics gates pass, with explicit assumptions and supported limits | One admitted CPU; pinned x86_64 QEMU/firmware profile; real isolation, ownership, fault and cleanup evidence |
| **R2 — Useful console preview** | R1 plus S1/S2 and C1–C4 | Native applications, usable storage, streams, editing, process control and recovery through the terminal |
| **R3 — Stable console reference** | R2 plus C5 and Stage 10's console qualification | Repeatable local developer workflows and long-run reliability on the named VM; no GUI dependency |
| **Hardened/network profile** | R1 plus applicable Stage 6 gates; 5.4E/5.5 for general network claims | Explicit threat model, trusted distribution, reviewed crypto and supported network behavior |
| **Physical console reference** | R3 plus selected Stage 8 device/hardware gates | One named physical machine, with its own firmware/device/recovery evidence |
| **Graphical product** | R3 and the application/security/device contracts needed for that graphical profile | Stage 9; UI remains in userspace and cannot replace the recovery terminal |

R3 is a **product acceptance milestone**, not a replacement for the engineering
release levels in [ENGINEERING_QUALITY.md](docs/ENGINEERING_QUALITY.md). It may be
qualified as a local/offline developer console while broader networking and hardware
remain unsupported. Credentials, hostile workloads, automatic updates and production
services require their additional security gates. Optional hardware features do not
all have to exist before a narrowly scoped console release can be dependable.

The initial reference is x86_64 QEMU, 512 MiB RAM, one admitted kernel CPU,
UEFI boot and serial I/O. The [versioned VM candidate](docs/REFERENCE_VM.md)
pins machine/CPU settings, tool versions, firmware identity and device/network
layout, with explicit no-NIC/network variants. It is not a qualified release
profile; external network responses are not deterministic fixtures. More RAM,
additional CPUs and physical devices are separate tested profiles.

## Engineering choices informed by research

These are planning directions for GenOS; candidate mechanisms still require their
own implementation decision and tests.

| Direction | Why it fits this project | Research |
| --- | --- | --- |
| Keep the Rust monolithic kernel and deepen its modules | Preserve working code while reducing ownership/unsafe coupling; no evidence currently justifies a rewrite | [Kernel foundations](docs/research/2026-09-kernel-foundations.md) |
| Enforce frame grants and eagerly preserve a bounded CPU state set | Make ownership and process isolation auditable before optimizing context switches | [Kernel foundations](docs/research/2026-09-kernel-foundations.md) |
| Native capability-explicit spawn, namespaces and bounded streams | General applications and composability can build on existing handles without implementing all of POSIX | [Console platform](docs/research/2026-09-console-platform.md) |
| Specify failure outcomes before choosing filesystem growth | Durability, uncertain commits and recovery cost matter more than the name of the data structure | [Storage research](docs/research/2026-09-console-platform.md) |
| Layer host/property tests, selected Miri/model checks, fuzzing and real CPU/device tests | Each catches different failures; no single pass proves the whole OS safe | [Verification research](docs/research/2026-09-kernel-foundations.md) |
| Prefer a versioned VirtIO reference and a conservative TCP baseline | Finish the real device/protocol lifecycle before multiqueue/offloads or algorithm experiments | [Network/hardware research](docs/research/2026-09-network-hardware.md) |
| Reuse maintained reviewed crypto/trust components when their platform prerequisites exist | Avoid custom cryptography and separate update verification from durable activation | [Trust research](docs/research/2026-09-console-platform.md) |

## Current baseline: GenOS 0.56

| Area | What exists now | What the evidence does not establish |
| --- | --- | --- |
| Boot and exceptions | UEFI map/handoff and kernel ELF admission; BSP/reentry guard; 2 MiB owned kernel stack; normalized exceptions; fourteen stack guard pages and measured usage; protected IDT | Exhaustive firmware map/exit retries, nested/return-fault qualification or complete CPU-state qualification |
| Page protection | NX/WP and supported SMEP/SMAP; user mapping and linked kernel section permissions; reference-profile physical alias sealing | Every mapping/device profile, DMA lifetime or arbitrary firmware topology |
| Memory | Owner/generation grants, pinned user mappings, read-only user sharing, bounded kernel-buffer CPU leases/device pins, dynamic VirtIO TX adoption, rollback, RAM hygiene, local translation retirement, bounded owner quotas, scoped IRQ access and per-open `mem` snapshots | Broader driver retirement/device quiescence, raw kernel-reference retirement or complete synchronization |
| Processes and authority | Ring 3, preemption, private eager x87/MMX/SSE state, typed handles, exact deferred request identity, bounded owned heap, exact ABI/layout/feature negotiation, capability-explicit spawn, bounded streams and lifecycle cleanup | Sustained heap pressure, tailored namespaces, full CPU-state qualification or stable application compatibility |
| Modules | Endpoint, pathname, CPU context, scheduler, native image, typed handle and process construction/copy/lifecycle/syscall modules; lexical unsafe inventory | Broader DMA/SMP ownership qualification or automatic semantic safety proof |
| Terminal | Quiet normal session; bounded editing and quoting; kernel-owned working directories and relative paths; session replacement; file/job commands, installed native utilities, bounded pipelines, DNS/ICMP tools, `mem` and ordered guest shutdown/reboot | Mutable-storage executable launch/search paths or full foreground job control |
| Storage | Bounded GFS2 snapshots, ATA/PCI discovery, host inspection/repair, uncertain-commit write quarantine, atomic RAM mount, offline tools, authorized serial backup/restore/repair and a 2,361-image fault corpus | General filesystem capacity, live reconciliation, physical power-loss qualification or production data safety |
| Network | Modern VirtIO/MSI-X, IPv4, bounded concurrent TCP, socket waits and fault tests | General Internet TCP behavior, multi-process fairness at scale, arbitrary streams or secure traffic |
| IPv6 | SLAAC, DAD, neighbor/control parsing and router echo; host-tested bounded kernel UDP/ICMPv6 errors, IPv4-independent initialization and native A/AAAA lookup over IPv4 UDP | IPv6 userspace sockets, IPv6 DNS transport/configuration, native IPv6-only boot or complete host conformance |
| SDK | A separately built native ELF executes and is reclaimed; three independently built storage-installed utilities launch by name with exact APP-envelope compatibility checks | Mutable-storage executable launch, packages or a maintained ABI/SDK compatibility promise |
| Verification | Host tests, parser CLI/mutation tests, scoped QEMU suites, negative harness tests and retained per-run evidence | All-green candidate CI, current-head repeated-boot qualification, sustained qualification, whole-kernel verification or real-hardware support |

Evidence, test totals and exact commits: [VERIFICATION.md](docs/VERIFICATION.md).
The September 8 research refresh was documentation-only; September 22 records
implementation and its separate verification. Current source, limitations and evidence
must agree before an item can move to Integrated.

The original kernel-and-console checklist has **100 criteria**, with **26 checked
at `98c8b38`**. Run `python3 tools/console_progress.py` for the audited count;
its frozen baseline rejects renamed, inserted or removed criteria. This is a
count of scoped checklist results, not work effort, product completeness or a
stable-release percentage. On 2026-09-23 the count is **50/100 (50%)**:
39/60 kernel foundations, 6/8 bounded-storage criteria, 5/19 application and
terminal criteria, and 0/13 console-qualification criteria.
On 2026-10-10, published independent CI execution and enforced required checks
close F0.3, bringing the audited count to **51/100 (51%)**, including **40/60**
kernel-foundation criteria. The four strict CPU/IRET probes now pass on an explicit
KVM CPU variant. On October 13, PR #9 merged after all eighty required checks
passed, closing F0.1 and bringing the count to **52/100**, including **41/60**
kernel-foundation criteria. Full F1 qualification and independent reproduction remain open.
On October 19, the scoped C1 owned-heap and compatibility criterion brings the
audited count to **53/100**: **41/60** kernel foundations, **6/8** bounded storage,
**6/19** applications and terminal, and **0/13** console qualification.
After the October 20 BA/BB/BC batch, its audited count was **62/100**:
**41/60** kernel foundations, **6/8** bounded storage, **15/19** applications and
terminal, and **0/13** console qualification. The batch closes capability-explicit
spawn, file/network tools and the two pipeline criteria. The [clean merged-source
test and criterion audit](docs/VERIFICATION.md#october-20-babbbc-merged-acceptance-and-roadmap-audit)
retain fresh evidence for every newly checked criterion. F1.2 remains blocked
and unchecked. After the BD/BE/BF merged-source test and skeptical criterion audit,
the count reached **65/100**: **41/60** kernel foundations, **6/8** bounded storage,
**18/19** applications and terminal, and **0/13** console qualification. All three
newly checked C4 items have real retained local evidence on clean `dd4a4f0`;
see the [merged acceptance and audit](docs/VERIFICATION.md#october-20-bdbebf-merged-acceptance-and-roadmap-audit).
Full C3 job control and C5 qualification remain unchecked.

After the BJ/BK/BL merged-source test and criterion audit, the historical count was
**67/100**: **43/60** kernel foundations, **6/8** bounded storage, **18/19**
applications and terminal, and **0/13** console qualification. That batch changed
only F5.1 from unchecked to checked, from a pre-batch count of **66/100**.
Its interrupt-sharing criteria have retained passing local evidence; F1.2,
F3.1/F3.2 and F5.2–F5.4 were unchecked at that audit; later local F3.1
evidence and current F5 status are recorded below. See the
[merged acceptance and audit](docs/VERIFICATION.md#october-20-bjbkbl-merged-acceptance-and-roadmap-audit).

The CD/CE/CF batch started at **68/100** on `9c0bdae`. After its criterion audit,
the historical merged checklist audited at **70/100**: **46/60** kernel foundations,
**6/8** bounded storage, **18/19** applications and terminal, and **0/13**
console qualification. This count records the scoped evidence beside each item;
F3.1 and F5.3 retain passing local evidence. At that audit, F5.4 returned to Partial because the
combined dynamic-TX interrupt/reset proof was not retained. Full
`cargo xtask test` passed on clean merged `b5f733f`, superseding the earlier
full-suite deadline failures for this source. See the
[CD/CE/CF acceptance and audit](docs/VERIFICATION.md#october-21-cdcecf-merged-acceptance-and-roadmap-audit).

The CJ/CK/CL batch adds retained local evidence for N1.5 and the two C5
workflow/concurrency items. Its [criterion audit](docs/MERGED_CJ_CK_CL_AUDIT.md)
checks every newly completed item; full C5 qualification remains open.

After CM/CN/CO, the [October 26 two-base audit](docs/MERGED_CM_CN_CO_AUDIT.md)
retains all nine newly checked items since `9c0bdae`, including N1.3/N1.4 since
`956acde`. The original console checklist then counted **74/100**:
**48/60** kernel foundations, **6/8** bounded storage, **18/19** applications
and terminal, and **2/13** console qualification. Stage 6 network criteria sit
outside that frozen denominator. Criterion evidence and a green merged full
regression are separate requirements; the audit records the latest run outcome.

The DA/DB/DC/DD/DE batch adds the scoped F4.1/F4.2 close-outs. Its
[skeptical criterion audit](docs/MERGED_DA_DE_AUDIT.md) retains both checkboxes:
**76/100**, including **50/60** kernel foundations, **6/8** bounded storage,
**18/19** applications and terminal, and **2/13** console qualification.
Combined-source regression outcomes remain separate from these retained
criterion proofs and are recorded in the audit.

The DF/DG/DH/DI/DJ batch retains F5.4's combined dynamic-TX interrupt/reset
proof, superseding its historical Partial status above. Its
[skeptical criterion audit](docs/MERGED_DF_DJ_AUDIT.md) keeps the batch's only
newly checked item: **77/100**, including **51/60** kernel foundations,
**6/8** bounded storage, **18/19** applications and terminal, and **2/13**
console qualification. The complete locked suite passed on clean `9b7313a`
after host transcript, update-child protocol and input-wakeup dispatch fixes;
all original tests and deadlines remain enforced. F5.2, F7.2, SEC4/SEC5, N2 and
full C3 job control remain Partial. The audit retains raw failed attempts and
the final uninterrupted passing execution separately.

The December 27 reference boots close C3 job control: **78/100**, including
**51/60** kernel foundations, **6/8** bounded storage, **19/19** applications and
terminal, and **2/13** console qualification. This counts checklist entries. It
is not a stability claim.

Current bounds matter: 9 managed asynchronous process slots including the shell;
32 unified handles per process including 4 file and 4 socket handles; 8 child
records per owner with a selectable admission quota of 0..8; 32 VFS nodes;
1 MiB files sharing 2 MiB under `/USER`; 64-byte paths; 80-byte console writes; 128-byte socket queues;
32 heap pages per process within the existing 64-frame owner quota;
4 global passive handshake slots and 4 stream slots, with a combined 2-slot
per-owner ceiling; 8192 live dynamic frame grants
(32 MiB including tables), with bitmap address coverage of up to 8 GiB across 64 ranges. These are current limits, not the final product design.

## Immediate priority: foundation correctness gate

**Status: partial. No foundation-wide completion or stable-release claim.**

| Next work item | Why it comes next | Completion evidence |
| --- | --- | --- |
| **F0.5 — Independent reference reproduction** | PR #9 integrated with all required checks passing; independent artifact acquisition and review remain | Another reviewer reproduces the documented reference and retained artifact identities |
| **F1.2/F1.4 — Complete context and fault qualification** | Eager legacy state, private selectors, bounded zero-base/debug policy, fourteen guards and terminal entry ownership exist | Complete declared CPU-profile qualification and exact nested/return-fault evidence |
| **F3.2/F2.3 — Finish device and profile policy** | Reference-profile aliases, bounded read-only user sharing, dynamic VirtIO TX adoption, user copies, local retirement, quotas and kernel-buffer leases/device pins have proofs | Broader sharing/device retirement, device quiescence/isolation, new-consumer lifetime proofs and additional hardware/feature profiles |
| **S2 — Grow recoverable storage** | S1 failure semantics and the 1,906-image host model are qualified within stated device assumptions; offline GFS2 backup/read-only restore exists | Scalable file format, provider migration and physical-device qualification |
| **F4/F5 — Qualify ownership and concurrency** | Decomposition and CPU-local interfaces exist; broader ownership and concurrency qualification remain partial | F4 criterion close-out, bounded IRQ/masked duration and retained combined dynamic-TX delivery/reset schedules |
| **F6 — Coverage and sustained failures** | Mutation counts and short boots leave important state spaces unexplored | Coverage-guided targets, repeatable fault schedules, retained regressions and sustained-run accounting |
| **C1 → C2/C3 → C4 → C5** | Build application/stream/storage contracts before shell syntax depends on them | Complete visible console workflows, then stability qualification |

Work can proceed in parallel where interfaces are independent. Fixes to current
correctness defects and required test seams are allowed before R1; broad features
must not deepen a known ownership or isolation violation.

### F0 — Green, reproducible verification

**Owner:** build/test tooling. **Status:** checks published, enforced and integrated; independent reproduction remains open.

- [x] Pinned Rust 1.97.0 and declared 1.97 minimum; host/target builds and strict lint commands exist.
- [x] Separate normal debug/release, validation, no-NIC, network, storage and CPU proof commands exist locally.
- [x] Serial logs, image/source identities, fixture patches and scoped manifests exist; new CI jobs are configured in the local branch.
- [x] A versioned VM candidate and exact tool/firmware preflight exist; new normal evidence requires a fresh serial challenge, ordered readiness, unique retained run files and failure details. CPU-state and exception proofs reject duplicate/wrong-phase records.
- [x] September 22 local checks passed the complete suite, six malformed-boot cases, five BSP cases, eight original exceptions, strict reference acceptance and ten consecutive release boots. [Exact commits and limits](docs/VERIFICATION.md#september-22-foundation-implementation-and-verification) are part of the claim; no release level advanced.
- [x] **F0.1:** resolve authorized workflow publication; merge only after required checks pass on the exact reviewed head. Do not remove checks to bypass the permission restriction.
  Publication is resolved: [PR #9](https://github.com/ErzenXz/GenOS/pull/9)
  publishes the versioned required GitHub Actions jobs. Enforcement now covers
  eighty checks. The four strict CPU probes pass on clean `818a5b1` through the
  explicit KVM qualification variant with their original instructions and validators.
  All eighty required checks also passed on publication head `ab1b2fe`, verified
  by the live policy/success audit. PR #9 merged at `be6b221` with the identical
  reviewed tree. The frozen TCG failures are retained separately; independent
  reference acquisition/reproduction remains F0.5.
- [x] **F0.2:** pin/reference the compiler, QEMU machine/CPU, firmware hash, disk/device layout and test network; define the supported feature matrix and upgrade procedure.
  [REFERENCE_VM.md](docs/REFERENCE_VM.md) records the `genos-q35-tcg-v4` values, admitted/excluded feature matrix, artifact identity and profile-upgrade procedure. `reference-check` rejects wrong compiler/QEMU/firmware identities. Independent artifact acquisition and reviewer reproduction remain F0.5; this item does not qualify other hosts or devices.
- [x] **F0.3:** verify all required CI lanes actually run independently and are required by repository/release policy. A warning in one lane must not hide results from the others.
  All seventy-six prior named GitHub Actions checks completed independently on `ae586e1`:
  72 passed and four failed, with no hidden/skipped/cancelled lanes. `main`
  now requires 83 contexts, including direct driver rediscovery, lifecycle
  overflow regression and four interrupt-phase admission cases, bound to the Actions app with strict base freshness and
  admin enforcement; force pushes/deletion are disabled. The read-only
  [policy audit](docs/CI_POLICY.md) retains API readback/execution evidence and
  rejects missing, duplicate, wrong-app, stale or unexecuted lanes. Its success
  mode refuses any failed lane. This closes enforcement/execution only.
  A real fallback-to-PIT clock regression and two immutable-source coverage
  lanes are additionally enforced, with all unrelated policy fields preserved.
- [x] **F0.4:** test the harness itself: omitted, duplicated, forged, wrong-phase and stale success evidence must fail. Retain incomplete/failing manifests and stderr, not just successful runs.
  Normal, validation, network, memory, CPU and fault evidence now use exact, ordered contracts with negative and live-prefix tests. Deliberately failed reruns and their manifests remain retained; these markers are test evidence, not authenticated remote attestations.
- [ ] **F0.5:** reproduce clean builds on the supported host lanes, publish artifact hashes/provenance and make another reviewer reproduce the documented reference run.

### F1 — Complete exception and interrupt entry

**Owner:** architecture/context modules. **Status:** base entry delivered; extended context/containment open.

- [x] Normalized vector/error/frame handling, explicit user termination/kernel halt, dedicated emergency stacks and IDT write protection have scoped reference proofs.
- [x] Eight original user/kernel exception cases and six page-protection probes are reported as passing; BSP/reentry checks and the owned boot-stack fix are implemented.
- [x] Checked UEFI byte decoding and kernel handoff admission reject descriptor truncation/capacity, overflow, overlap and unretained boot/kernel/initrd memory. See [MEMORY.md](docs/MEMORY.md) for the trusted-pointer boundary and rejection fixtures.
- [x] The [bounded eager CPU-state policy](docs/CPU_STATE.md) preserves x87/MMX/XMM0–15/MXCSR, initializes fresh process state, disables OSXSAVE/PKE and enforces soft-float kernel compilation. A real Ring 3 fixture covers six processes, direct/yield syscalls, preemption, fault/reuse and exact frame reclamation.
  The latest fixture extends that evidence to eight fresh/reused images;
  nonzero x87 metadata qualification remains F1.2.
- [x] The [kernel ELF load plan](docs/KERNEL_ELF.md) validates the whole image before allocation/copy; six malformed-image VM cases prove rejection before kernel entry and explicit QMP guest shutdown.
- [x] Seven kernel stacks have fourteen inaccessible guards with boot-time mapping readback; four selected CPU faults prove exact guard addresses and deliberate containment.
- [x] **F1.1:** validate complete BootInfo and firmware maps: descriptor count/stride/version, checked ranges, map growth, stale exit keys, overlap and reserved kernel/firmware/device memory. Capacity exhaustion must not silently truncate.
  **Implemented, local evidence:** the [criteria checklist](docs/F11_BOOT_HANDOFF.md)
  and [retained close-out record](docs/F11_CLOSE_OUT_EVIDENCE.json) cover all
  descriptor/handoff/device admission criteria, bounded allocation-free map
  growth/stale-key retry, all three retained-page allocation-failure cutoffs and
  initrd slice-size rejection. On clean `dfe9a0b`, all 19 VM cases, 1,621 bounded
  host exit-fault paths and the full `cargo xtask test` pass on `genos-q35-tcg-v4`.
  The byte/read/exit limits and trusted typed-pointer boundary remain explicit.
- [ ] **F1.2:** inventory all process-visible register state. Implement a bounded, CPUID-validated eager XSTATE save/restore policy, with a justified narrower fallback; define initial state and kernel FPU/SIMD use. Test every enabled component through preemption, syscall, fault and reuse.
  **Blocked: nonzero FOP/FIP/FDP qualification needs a CPU backend that preserves those fields (for example Linux x86_64 KVM), unavailable on this macOS arm64 host.** The [acceptance checklist and evidence map](docs/CPU_STATE.md#f12-acceptance-checklist-and-evidence-map) enumerate every criterion. The bounded eager FXSAVE64/selector/zero-base policy has local evidence, now extended to eight peers with x87-live and MMX-live #UD, private MXCSR status, pending #MF, reuse and four-peer allocation rollback. The strict `cargo xtask test-xstate-metadata` probe retains nonzero metadata comparisons and fails on pinned TCG instead of accepting zero-only evidence. [Close-out results](docs/VERIFICATION.md#october-19-f12-close-out-audit) retain the exact successful payload gate and failed metadata qualification; F1.2 remains unchecked until the final criterion passes.
  The [October 20 refresh](docs/VERIFICATION.md#october-20-f12-evidence-refresh-and-bounded-runner) retains a fresh clean-source full gate, 21 CPU admission/ISA/reset cases, bounded QMP exhaustion/cleanup tests and raw evidence that survives build cleanup; the strict metadata criterion remains blocked.
- [x] **F1.3:** give boot, privilege, interrupt and emergency stacks inaccessible guards and usage measurements. Overflow must reach controlled containment instead of adjacent corruption or unexplained reset.
  [All seven stacks](docs/KERNEL_STACKS.md) have fourteen guards, high-water readings and sixteen real CPU cases, including every guard and a compiler-generated 12-KiB frame probe. Same-IST/NMI nesting and return faults remain F1.4.
- [ ] **F1.4:** specify and test NMI/machine-check/same-IST nesting, fault-during-return and malformed return state. Recover only where a safe recovery contract is demonstrated; otherwise halt deliberately.
  **Blocked: current-source strict IRET qualification requires Linux x86_64 with usable KVM, unavailable on this macOS ARM host; physical qualification requires an exposed x86_64 test machine.** The [criteria/evidence map](docs/F14_RETURN_QUALIFICATION.md#close-out-criteria-and-evidence-map) covers every published IST claim/release state and both active-flag edges with fourteen real NMI fixtures. The complete 40-case TCG matrix has 38 passes and the two unchanged strict IRET failures. Full `cargo xtask test` on clean `ffbcb4f` passes mapping/memory/boot/recovery/scripting, then fails the unchanged pipeline deadline; the separate unchanged pipeline retry passes both modes. Those branch runs did not establish an uninterrupted full-gate pass; see the [merged-batch audit](docs/MERGED_BATCH_AUDIT.md) for the integration follow-up. [Tracked raw proofs](docs/evidence/f23-f14/index.json) retain exact identities, QMP registers, CPU frames, UART exhaustion and cleanup. Arbitrary storms, MCIP-active second machine checks, SMP and recovery remain unsupported; this item stays unchecked.
  **December 27, host evidence only:** Interrupt returns now validate the
  saved frame directly and faults name their exact owner. The containment
  matrix grows to 43 cases, whose new fixtures compile and have not run.
  Strict KVM IRET and physical evidence stay open. Where this differs from the
  text above, this note is current.
- [x] **F1.5:** test missing/mixed CPU features and unsupported ISA use before admitting general applications. Record exactly what the reference CPU contract permits.
  [The admitted reference contract](docs/CPU_FEATURES.md) has eighteen passing kernel-lane CPU cases. Two actual FXSR/SSE-disabled variants fail in firmware before GenOS entry and remain explicit unsupported platform cases; injected CPUID samples test kernel rejection without relabeling those failures.

Research basis: [kernel foundations](docs/research/2026-09-kernel-foundations.md).
F1's earlier checked entries described the delivered entry slice; they did not close
these remaining CPU-state and hardware obligations.

### F2 — Hardware-enforced page protections

**Owner:** mapping and architecture modules. **Status:** protection bits and selected mappings proven; alias policy partial.

- [x] Required NX/WP and supported SMEP/SMAP are enabled/read back; linked sections, IDT, user data and stacks receive explicit permissions.
- [x] Current explicit mapping APIs reject W+X; real faults test the selected protections.
- [x] **F2.1:** enforce a physical-frame permission/alias policy across the kernel direct map, temporary loader mappings, user aliases, remapping and protection changes. A writable alias must not silently defeat executable/read-only authority.
  The admitted identity-mapped firmware topology is frozen, retained direct-map leaves are NX except text, published RX/RO user frames seal writable supervisor aliases, and dynamic aliases/reprotection are refused. Three hardware fault probes exercise the permission boundary; arbitrary firmware/device mapping profiles remain unqualified.
- [x] **F2.2:** centralize user-copy lifetime/range validation and mapping updates behind reviewed interfaces; retire translations before backing storage can be reused.
  A single bounded paging copy interface validates the whole range, owner, root, tables and pins before transfer. Mapping construction requires an inactive root; local retirement precedes unpin/scrub/reuse. DMA/raw-reference lifetime remains F3.2.
- [ ] **F2.3:** extend actual CPU access tests across every mapping family and feature profile, including stale translations, cross-process aliases and failed protection changes.
  **Blocked: qualification beyond the admitted single-BSP QEMU profiles requires physical x86_64 hardware and additional named firmware/device profiles unavailable in this session.** The [criteria checklist](docs/CPU_ACCESS_TESTS.md#close-out-criteria-and-evidence-map) and [tracked evidence](docs/evidence/f23-f14/index.json) cover 184 exact CPU faults plus four shared-lifecycle runs across all SMEP/SMAP combinations: fourteen kernel guards, seven stack NX cases, sections/IDT, retained loader/firmware/APIC and an observed 2-MiB leaf, user mappings, stale translations and denied protection changes. Four actual NX-disabled variants exclude protection/user publication. Rollback, exhaustion, revocation and exact reclamation pass. Full `cargo xtask test` on clean `ffbcb4f` fails later at the unchanged pipeline deadline; a separate unchanged pipeline retry passes both modes. Those branch runs did not establish an uninterrupted full-gate pass; see the [merged-batch audit](docs/MERGED_BATCH_AUDIT.md) for the integration follow-up. Framebuffer/new drivers, other firmware topologies, PCID and SMP are outside the admitted contract. This item stays unchecked pending the named hardware qualification.
  **December 27, host evidence only:** Supervisor permission changes are
  transactional, with rollback and exhaustion tests. Guest translation checks
  and additional hardware profiles stay open. Where this differs from the text
  above, this note is current.

### F3 — Transactional physical and virtual memory

**Owner:** allocator/address-space modules. **Status:** bounded owner/generation grants, mapping pins and rollback delivered; sharing/device policy incomplete.

- [x] Lossless bitmap reclamation, fragmented-map tests, zero-before-grant, scrub-before-release and scoped IRQ allocator access exist.
- [x] All ten reference process-construction allocation cutoffs restore the live-frame baseline; `mem` observes an increase for a running job and return after cleanup.
- [x] Private-field owner/generation grants, exact user mapping pins, stale-root denial and unlink-before-release now use one production ledger; host and VM probes exercise denied authority and exact reclamation.
- [x] `/MEMORY.STATUS` captures immutable bytes per open handle; Ring 3 interleaved reads retain the original report while a live process changes allocation, then close/reuse and kill/reap restore the baseline.
- [x] **F3.1:** make grants carry enforceable owner/allocation identity; define explicit sharing and pinned device buffers. A physical address alone must not authorize release.
  **Implemented, local evidence:** the [criterion checklist](docs/FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence) maps sealed owner/allocation identity, explicit CPU leases/read-only NX imports, exclusive device pins, address-only denial, exhaustion and cleanup to retained tests. The real VirtIO TX consumer now pins one order-0 page before publication and releases it only after terminal reset. [Clean-source evidence on `bdc2a8c`](docs/evidence/f3-device/README.md) retains host/Miri, memory rollback, HTTP execution and native shutdown/reboot reset/reclamation. Queues/RX remain permanent. Earlier full-suite TCG deadline failures and the untouched-baseline comparison remain retained; clean merged `b5f733f` now passes the full suite (see the acceptance audit above).
- [ ] **F3.2:** retire references, mappings, translations and device use before scrubbing/reuse. Wrong-owner, stale-generation, duplicate, aliased and pinned releases must leave state and bytes unchanged.
  **Partial, local evidence:** user PTE pins, inactive-root construction/teardown, CR3 retirement with PCID/global retention disabled, and unlink-before-release are implemented. Buffer release rejects every outstanding lease/pin before scrubbing; stale/foreign retirement is denied. The [criterion checklist and current reusable-page caller audit](docs/FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence) record volatile table-entry access without escaping static references and clone rollback that unlinks before child release. The current reusable-page caller audit now includes imported alias revocation and validation-only raw reads; future consumers require a new lifetime proof. Terminal reset retirement is now implemented for the trusted coherent VirtIO TX page; physical-device quiescence, device-translation policy and isolation remain open. Future SMP requires the separate acknowledged shootdown contract.
  The single-buffer [VirtIO TX queue](docs/TX_QUEUE_OWNERSHIP.md) now quarantines
  timeout/malformed completions before another buffer or descriptor write;
  its dynamic TX allocation is released only after terminal device reset. RX/queues remain permanent; broader device retirement stays open.
  [RX completion batches](docs/RX_QUEUE_OWNERSHIP.md) now validate every ID,
  duplicate and backing extent before the first copy/repost, while retaining
  IRQ readiness during immutable batch draining. Device isolation remains open.
  **Blocked (physical quiescence criterion):** qualification needs a named physical x86_64 machine/device unavailable on this macOS ARM host. IOMMU isolation/device-translation policy and broader driver retirement remain missing software, not external-permission blockers. See the [retained criterion map](docs/evidence/f3-device/README.md).
  **December 27, host evidence only:** RX buffers and queue rings now have
  dynamic owners released only after an observed device reset, peer memory is
  charged to its owner, and duplicate-table teardown is refused. RX and queue
  memory is therefore no longer permanent. Guest validation, IOMMU isolation,
  physical quiescence and SMP retirement stay open. Where this differs from
  the text above, this note is current.
- [x] **F3.3:** define contiguous/ordered allocation and early-boot versus runtime allocation contracts; measure metadata overhead and maintain explicit RAM/region ceilings.
  Runtime grants are order-0 only, with no adjacency promise; firmware boot allocations and admitted runtime regions have separate owners. Metadata measures 591,760 bytes; usable coverage is bounded to 8 GiB/64 regions and live grants to 8192. Contiguous DMA allocation is not advertised.
- [x] **F3.4:** audit existing constructors/destructors and failure boundaries, including page-table splitting, partial ELF load and handles. Recoverable failure must leave no leaked authority or frame. Apply the same gate when C1 later introduces heap/mapping growth; R1 does not require that later application feature.
  [Construction audit](docs/CONSTRUCTION_FAILURES.md) maps publication and rollback for supervisor splits, user roots/pages, partial ELF/stack, process/file/socket handles and bounded RAM VFS nodes. Failed teardown now halts instead of returning a recoverable error with live authority. All ten process allocation cutoffs, the network/SDK lanes, six exact-address CPU faults and strict clean-source reference boots passed on the audited code. A separate 30-second no-HTTP validation timing miss remains retained and is not concealed by the passing targeted rerun; broader F6/F7 reliability gates remain open.
  C1 now implements [owned heap growth](docs/USER_HEAP.md); the same rollback
  gate covers all 32 real heap allocation-failure positions and exit cleanup.
- [x] **F3.5:** add bounded memory-pressure behavior, per-owner accounting and a coherent per-open or versioned-retry diagnostic snapshot; `/MEMORY.STATUS` must stay coherent across partial reads.
  Each non-kernel owner has a 64-frame quota including tables, with 256 ledger entries reserved from user admission. Denial preserves other owners and rolls back partial construction; two production pressure cycles and interleaved Ring 3 report reads prove bounded behavior. No swapping/OOM victim policy is implied.

Contract and current limits: [MEMORY.md](docs/MEMORY.md). Scrubbing is RAM hygiene,
not proof of cache erasure or physical remanence protection. Owner/grant enforcement
and its bounded scope are described in [FRAME_GRANTS.md](docs/FRAME_GRANTS.md).

### F4 — Kernel ownership and decomposition

**Owner:** each subsystem maintainer. **Status:** F4.1/F4.2 decomposition and ownership criteria have retained local qualification on their named source; F4.4 has separate unsafe-boundary review evidence.
Clean merged `74241df` passed the full locked suite; the [batch audit and retained execution](docs/MERGED_DA_DE_AUDIT.md) distinguish that result from the historical criterion capsules.

- [x] Endpoint authority and canonical pathname policy execute in host-tested modules; a lexical unsafe/assembly inventory retains source context.
- [x] **F4.1:** split process state, CPU context, scheduler policy, ELF loading, user-copy, lifecycle, syscalls and remaining typed handles into modules with clear failure/cleanup interfaces.
  **Implemented, local evidence:** the [complete criterion map](docs/F4_CLOSE_OUT.md#f41-criteria)
  accounts for every named adapter and all ten handle kinds, including negative,
  exhaustion, cancellation, copy-out and exact reclamation proof. Clean `a112f66`
  passed the unchanged [full regression](docs/evidence/f4-qualified/result.json)
  through the locked runner. No remaining criterion for this scoped item.
- [x] **F4.2:** classify every mutable object as boot-only, coordinator-owned, IRQ-shared or emergency-safe; replace raw global mutation with scoped access that cannot leak mutable borrows.
  **Implemented, local evidence:** [ownership/caller review](docs/F4_CALLER_REVIEW.md)
  includes newer growth-provider, AP-parking and isolated VM-probe roots. Scoped
  callbacks and permanent hardware claims retain borrow/refusal/retirement proof;
  checked records cover all 89 initialized lexical static occurrences, with nine
  negative/capacity/cleanup regressions. Clean `a112f66` passed the unchanged
  [full regression and retained criterion proof](docs/F4_CLOSE_OUT.md#f42-criteria).
  No broader DMA, SMP runtime or hardware support is implied by classification.
- [x] **F4.3:** keep rendering/terminal presentation outside storage, scheduling, lifecycle and transport ownership. Add dependency checks that fail on forbidden imports/mutation paths.
  Neutral text/geometry types replaced authority-module imports from display; a checked dependency rule rejects forbidden imports and mutable authority borrows in presentation. The normal reference boot passed on `3e55272`; [module contract](docs/MODULE_DEPENDENCIES.md). This slice did not independently close F4.2; F4.4 has separate review evidence below.
- [x] **F4.4:** review caller obligations, aliasing, synchronization, assembly clobbers and failure containment at every unsafe boundary, including unsafe Send/Sync. Inventory presence alone does not close this review.
  **Implemented, local evidence:** [626 current per-site semantic records and criterion map](docs/F4_UNSAFE_REVIEW.md)
  cover current Rust/assembly boundaries and pin caller/FFI/linker source context.
  Initrd lifetime, firmware free, failed-pin backend and intentional-fault
  boundaries are corrected with negative/exhaustion/cleanup coverage.
  Full cargo xtask test passed on clean `15418aa`, including all 188 protection
  cases. [Hashed retained execution](docs/evidence/f4-unsafe/index.json) records
  source/profile and cleanup proof; no independent-human or hardware certification is claimed.
- [x] **F4.5:** document ABI, scheduler, interrupt, storage and driver decisions, compatibility and rollback; remove or migrate dormant tests so they really compile against production modules.
  [ADRs 0009–0012](docs/adr/README.md) record the current ABI, single-BSP scheduler/interrupt, driver and GFS2 trade-offs with failure and rollback boundaries; [COMPATIBILITY.md](docs/COMPATIBILITY.md) tracks public formats. A [test-wiring guard](tools/test_kernel_test_wiring.py) checks every standalone kernel test file and proves its named tests compile through production modules, including exception, file/job/recovery, IPv6/network/storage and native spawn tests. The ADRs remain Proposed and did not independently close F4.1/F4.2; release review remains open; F4.4 has separate review evidence above.

### F5 — Explicit single-core and concurrency model

**Owner:** architecture, scheduler and device coordinators. **Status:** F5.1/F5.3 have retained local evidence for the BSP policy; F5.4 now retains combined dynamic-TX delivery/reset proof for finite BSP schedules; complete-span/mixed-workload latency remains partial under F5.2.

- [x] Non-BSP/repeated entry is rejected; one/four-vCPU reference tests still admit one kernel CPU.
- [x] IRQ rules and scoped allocator access exist; nested IF preservation has a real CPU probe.
- [x] **F5.1:** guard all state shared with interrupts, and assert allowed execution context and lock order in debug/validation builds. No handler may wait on a lock held by the interrupted context.
  **Implemented, local evidence:** six ranked adapters refuse before borrowing;
  seven host tests cover all 36 rank pairs, capacity and unwind cleanup. All 22
  specialized guard, emergency/TSS, delayed input/allocator and startup-admission
  cases were rerun on clean source. Raw logs, fixtures, hashes and live QMP proofs
  are tracked under `docs/evidence/f5/`, independently of regenerable build output;
  `python3 tools/retain_f5_evidence.py --verify` replays them. The
  [criterion map and state audit](docs/IRQ_GUARDS.md#october-20-retained-close-out)
  identify exact source/profile and each proof. Terminal nested entry still halts;
  this does not qualify recoverable nesting, SMP or masked-duration budgets.
- [ ] **F5.2:** bound IRQ work and masked duration; move blocking/expensive device work to coordinators. Record worst observed latency under the declared workload.
  Partial: expensive timer/device work remains deferred to coordinators. The
  [sampled-callback regression campaign](docs/IRQ_GUARDS.md#october-21-sampled-callback-budgets)
  retains 384 masked samples (maximum 38,411,000 TSC cycles) and 48 returning
  IRQ samples (maximum 1,887,000), with enforced validation caps and real
  exceeded-cap halts. A [masked syscall dispatch campaign](docs/IRQ_GUARDS.md#october-27-masked-syscall-dispatch)
  now separately samples real Ring 3 dispatch, enforces a 64,000,000-cycle
  regression cap and rejects an actual one-cycle cap. Complete raw CLI/entry/IRET
  spans, teardown and a combined storage/network/process latency campaign still
  lack full-span budgets. These are local engineering gaps, not an external blocker.
  **December 27, host evidence only:** Measured images now time raw CLI,
  interrupt-gate, syscall, IRET and teardown spans, and synchronous UDP/TCP
  exchanges run in the coordinator. The spans enclose some enabled execution,
  so they are upper bounds and not exact IF-off durations. Guest maxima,
  budgets derived from them and adversarial delivery stay open. Where this
  differs from the text above, this note is current.
- [x] **F5.3:** put current process/address space/scheduler-local/interrupt-local state behind a per-CPU-ready interface, while retaining exactly one active CPU in R1.
  **Implemented, local evidence:** scoped runtime/scheduler records plus one
  architecture companion now own tables, all seven stacks, entry ownership and
  trampoline return/xstate/selector pointers. The IDT retains its isolated sealed
  page; every trampoline pointer clears before return. The [caller audit and
  criterion map](docs/CPU_LOCAL.md#october-21-architecture-boundary-and-delivery-evidence)
  retain layout/refusal tests, 128 real dispatch/reclamation cycles and four-vCPU
  BSP admission. Exactly one runtime CPU remains admitted in R1; the separate
  H-SMP parking image does not enable AP runtime scheduling.
- [x] **F5.4:** test delayed/nested interrupt delivery during allocation, context changes, request cancellation and device completion, with forward progress and ownership checks.
  **Implemented, local evidence for finite BSP schedules:** the
  [criterion map](docs/CPU_LOCAL.md#f53-and-f54-acceptance-checklists) combines
  delayed allocation/exhaustion, 128 contexts with pending PIT requests across
  eight publication/CR3/retirement windows, 36 cancellation/stale-completion
  schedules, and terminal nested #PF/NMI containment. The
  [retained dynamic-TX campaign](docs/CPU_LOCAL.md#october-27-retained-dynamic-tx-delivery-and-reset)
  on `65ee9e1` now proves 128 hardware used-ring completions under nested masking
  in both caller IF states, subsequent PIT/MSI-X progress, Busy denial, and a
  cancelled 129th completion. Observed terminal reset reclaims exactly one TX
  page, clears the descriptor, retains queue DMA ownership and rejects stale
  retirement/republication across sixteen retries. Raw serial/QMP records,
  fixture and source/image/profile hashes are tracked in `docs/evidence/f5/`;
  `python3 tools/retain_f5_evidence.py --verify` replays the current dynamic proof
  separately from historical permanent-TX evidence. Recoverable arbitrary
  nesting, arbitrary interleavings, physical DMA and sustained latency
  qualification remain outside this finite reference-profile result.
- [x] **F5.5:** define local TLB retirement now and the future acknowledged cross-CPU shootdown contract. Actual SMP implementation belongs to Stage 8 and cannot be enabled early.
  [The local ordering and future acknowledgment contract](docs/TLB_RETIREMENT.md) documents disabled PCID/global retention, conservative invalidation/CR3 switches and real-CPU root/reuse tests. AP admission remains disabled; no cross-CPU shootdown code is claimed.

### F6 — Test boot, release boot, fuzzing, and fault injection

**Owner:** subsystem test owners and harness tooling. **Status:** coverage-guided campaigns have local evidence; single-boot long-run qualification remains incomplete.

- [x] Explicit normal/validation policies; normal interactive tests use visible results and reject development trace leakage.
- [x] Retained deterministic ELF/network/socket mutation inputs, exact fault evidence parsers, allocation injection and selected packet/storage failures exist.
- [x] **F6.1:** finish the normal startup cost/dependency audit. Optional devices must fail within declared deadlines and cannot make the local terminal depend on a test server or fixture.
  Real normal release boots without a storage controller, with an empty controller, and with a NIC but no host test service each reached a fresh Ring 3 terminal within the declared 60-second budget. Retained per-run commands, environment/source/image identities and visible `echo`/`net`/`mem` transcripts live under `build/startup-dependency-evidence/`; see [verification](docs/VERIFICATION.md#september-23-dependency-and-format-slices).
- [x] **F6.2:** add coverage-guided targets for boot maps, ELF, paths, partitions/snapshots, Ethernet/ARP/IP/ICMP/UDP/DHCP/DNS/TCP, descriptors and syscall/handle operation sequences. Preserve every fixed counterexample with an invariant and replay command.
  Nineteen host-only libFuzzer targets now cover every listed parser/sequence
  family through production admission and bounded ownership assertions. New
  targets cover MBR partitions, GFS2 snapshots, DNS, Ethernet/ARP/ICMP and syscall
  sequences; retained malformed inputs and exact replay commands are listed in
  the [criteria/evidence checklist](tools/coverage-fuzz/README.md#f62-acceptance-checklist-and-evidence-map).
  Implemented, local evidence: clean `3fe6d37` completed 10,000 inputs per target
  (190,000 total), with nonzero coverage and corpus growth for all nineteen.
  The [retained index](docs/F62_CLOSE_OUT_EVIDENCE.json) binds full logs, manifests
  and 1,053 final corpus inputs; 49 regression fixtures and all 24,797 prefixes
  replayed successfully. The complete `cargo xtask test` passed on clean
  `d5f4fd2`, including 188 CPU mapping-access cases and the final console workflow.
  This is bounded host parser and sequence evidence; no exhaustive coverage, physical
  device qualification or remote integration is claimed.
- [x] **F6.3:** run Miri on compatible pure Rust modules; pilot bounded model checking on small ownership/generation models. Pin tool versions and expose unsupported cases. Neither tool is a whole-kernel proof.
  Pinned nightly Miri now covers 136 production-selected pure Rust tests, including boot/interrupt phases, logical clock transition, syscall diagnostics, permanent DMA claims, RX/TX ownership, scoped framebuffer and VFS snapshot additions; see [scope and exclusions](docs/PURE_RUST_VERIFICATION.md). The bounded ownership model explored 3,257,436 sequences/19,248,492 transitions through depth six, including a retained injected pin-bypass counterexample. CPU/device execution, unsafe sites outside the selected modules and unbounded executions are not covered.
- [x] **F6.4:** expand deterministic allocation, copy failure, cancellation, partial I/O, power-loss, packet corruption/loss/reordering/zero-window, IRQ and device-reset schedules. Test recovery failing again.
  Implemented, local evidence: the [criterion checklist](docs/FAULT_SCHEDULES.md)
  maps every family to bounded production-path schedules, repeated failed
  recovery, exhaustion and cleanup assertions. The [retained index](docs/F64_CLOSE_OUT_EVIDENCE.json)
  identifies clean `dbf9372`, 24 tests selected by the schedule filter, 198 independently
  decoded storage image/result checks and the complete passing `cargo xtask test`
  (572 kernel tests, all 52 CPU protection probes and final console workflow).
  Earlier deadline/port failures are retained separately. This is finite host
  state-machine and reference-QEMU evidence; physical power loss/DMA, SMP,
  arbitrary interleavings and long-run qualification are not claimed.
- [x] **F6.5:** execute the configured 1000-boot lane and retain successes, first failure and source/profile identity. Five earlier local boots do not satisfy it.
  `cargo xtask test-repeat 1000` passed all 1000 fresh normal release boots on clean source `7b8caa9` and profile `genos-q35-tcg-v3`, with one unchanged image SHA-256 `806f6095d7586020a3455547b4e7c23e90a44eaa89d9210e255a0a66f48c1b59`; there was no first failure. Every boot exercised real `uname`, process launch/status/kill/reap and persistent file I/O. All manifests and 2000 serial/QEMU logs were retained under `build/fifty-repeat-evidence/7b8caa9/`; the independent audit rejects missing/duplicate/out-of-order boots and checked every log hash. This is a fresh-boot lane, not F6.6's single-boot 24-hour pressure or C5's 72-hour console workload.
- [ ] **F6.6:** qualify the existing kernel fixtures with at least 10000 lifecycle cycles and a proposed 24-hour single-boot memory/IPC/I/O pressure run. Record bounded caches, resource baselines, deadlines and coverage gaps. C5 later repeats and extends this with general applications and the complete console workflow; R1 does not depend on those later features.
  The [single-boot lifecycle lane](docs/LIFECYCLE_QUALIFICATION.md) passed 10,000
  actual Ring 3 cycles on clean `9a9913a`: 5,000 exits and 5,000 kills, exact
  per-cycle frame/slot reclamation and all 255 nonzero PIDs reused. It found and
  retained a production byte-counter panic, now fixed by saturating diagnostic
  totals. That historical run is debug-validation portability evidence on QEMU
  11.1.2 against the then-frozen v3 reference, not frozen-reference qualification.
  The proposed 24-hour mixed pressure criterion remains open.
  **Partial, fresh local evidence:** the separate documented
  [`cargo xtask qualify` harness](docs/PRESSURE_QUALIFICATION.md) now retains
  [10,000 cycles and a 30-minute pressure smoke](docs/evidence/f6.6/README.md)
  on the matching v4 environment. The smoke completes 160 batches of 64-frame
  quota exhaustion, real Ring 3 stream failure/cleanup and ATA snapshot readback,
  with exact frame/process/VFS/cache baselines and bounded host deadlines/logs.
  Full `cargo xtask test` passed on clean `0609d86`; earlier failures remain
  retained. The full 24-hour command is documented but unexecuted; no F6.6 closure
  or C5 qualification is claimed.
  **December 27, host evidence only:** The pressure fixture reads back full 1
  MiB files, lifecycle runs can include Ring 3 faults and long runs resume
  from hash-checked state. The fixtures compile. Neither campaign nor the
  24-hour run has executed. Where this differs from the text above, this note
  is current.

### F7 — Reviewable delivery process

**Owner:** change author and reviewer. **Status:** process defined; enforcement/evidence must accompany each release.

- [x] **F7.1:** produce buildable, reviewable commits; separate mechanical moves from behavior where possible and explain inseparable large changes.
  Four focused committed source steps each linked a validation boot image from an immutable source archive; follow-up harness and documentation commits are separated. Exact archive manifests and commit differences are retained locally. PR #9 is merged; independent review/reproduction remains F0.5/F7.4.
- [ ] **F7.2:** map each public guarantee to success, negative, exhaustion, cancellation and cleanup evidence; review the actual failing cases and unsafe sites.
  **Partial, local implementation:** the [32-family criteria/evidence map](docs/F72_REVIEW.md)
  and checked source/result index distinguish all five modes and justified N/A
  cases. Production GRD1 admission now rejects a malformed later record before
  publishing its valid prefix, with an explicit unsafe boot-pointer boundary.
  Historical execution covered seven parser regressions; the merged borrowed
  API has eight tests. The [retained old-source counterexample](docs/evidence/f7.2/README.md)
  stays failed; its bounded critical-path review is supplemented by the
  current [F4.4 per-site semantic review](docs/F4_UNSAFE_REVIEW.md).
  Clean `beda05f` passed full `cargo xtask test` (631
  kernel tests, all 188 CPU mapping cases, final console workflow); 143 exact
  host-test references and raw VM records are retained. Fresh exact-old-source
  cycle-232 and backward-clock counterexamples now retain serial/QMP and fixtures.
  The October 27 continuation adds checked old-source failure outcomes/artifacts,
  negative-N/A refusal and workspace production-source identity checks, and records
  twelve omitted historical observations with explicit provenance gaps.
  Four boot-policy host modes are now mapped; a fresh exact-old-source framebuffer
  replay retains failure on `c121a59` and passes on fixed/current sources.
  Remaining: audit all five protection modes and boot image restoration/actual VM
  boundaries; finish exhaustive historical counterexample/guarantee-boundary review
  and recover/reproduce required missing failure records. The
  [review checklist](docs/F72_REVIEW.md) distinguishes retained original failures,
  fresh reproductions, mutation controls and regression-only evidence.
  F4.4 retains its separate implemented local status. The [fresh full attempt](docs/evidence/f72-continuation/full-blocked.json)
  on clean `709fe09` never acquired the shared runner lock after 165.2 minutes;
  it was interrupted before `cargo xtask test` started. That attempt was later
  superseded by the [complete merged locked pass](docs/MERGED_DF_DJ_AUDIT.md#combined-source-execution-and-fixes)
  on clean `9b7313a`. The [integration host refresh](docs/evidence/f72-integration-2026-10-27/README.md)
  passes all five host suites on clean `00684c9` and checks all 145 mapped proofs
  against 321 production inputs; it does not replace that full run. No F7.2 closure is claimed.
  The [post-merge batch audit](docs/evidence/merge-batch-2026-10-21/README.md)
  retains a full passing regression on clean `ea3ca5e` and rechecks F4.4/F6.2;
  the remaining F7.2 review above stays open.
  **December 27, host evidence only:** The [release
  audit](docs/RELEASE_AUDIT.md) covers all five protection modes, checks 188
  historical manifests and replays four retained guard transcripts. The
  guarantee map binds 146 executed host tests to the merged sources.
  Protection cells, fresh image restoration, remaining transcripts and
  exhaustive review stay open. Where this differs from the text above, this
  note is current.
- [x] **F7.3:** retain migration/downgrade/rollback plans for every public format/interface and a release-specific limitations snapshot.
  [The 20-boundary inventory](docs/COMPATIBILITY.md) has matched-bundle, data-preserving rollback and candidate-limit plans. This closes the local planning slice only; a promoted release still needs exact-version mixed-version/rejection/rollback execution and reviewer sign-off.
- [ ] **F7.4:** require reproducible performance experiments and independent clean-build review. Do not optimize by removing required correctness work or relaxing a failing budget after the fact.
  **December 27, host evidence only:** Performance limits and an isolated
  build comparison exist. Two clean qualification builds on one machine
  produced identical kernel and UEFI hashes. Default UEFI builds remain
  nondeterministic. Full image comparison and independent reproduction stay
  open. Where this differs from the text above, this note is current.

### Foundation gate exit

R1 requires every remaining F0–F7 criterion applicable to the frozen single-core
reference profile, plus an honest bounded-storage failure contract under S1. A
review must record excluded CPU/device/security assumptions explicitly. SMP-specific
execution, general Internet operation and other hardware are not silently claimed
by passing this one profile. R1 alone is not a complete terminal product.

## Delivered experimental vertical slices

The historical Stages 0–5.4D delivered UEFI/kernel entry, framebuffer experiments,
Ring 3, capabilities, runtime ownership, bounded storage and bounded network slices.
Later work added concurrent TCP/MSI-X, IPv6 control, SDK execution, CPU protections,
transactional memory and terminal cleanup. Preserve those achievements in
[MILESTONE_HISTORY.md](docs/MILESTONE_HISTORY.md); do not repeatedly schedule them
as if missing or describe their narrow acceptance as production readiness.

## Stage 4 continuation — Storage integrity and useful capacity

**Status: partial. S1 fixes current failure semantics; S2 depends on S1 and F3/F4.**

SQLite's crash-testing discipline and littlefs's bounded recovery design are useful
references, not an automatic filesystem selection. See [storage/platform research](docs/research/2026-09-console-platform.md).

- [x] Dual snapshot format, synchronous commits, host inspection/repair and read-only recovery have bounded local proofs.
- [x] **S1.1:** reproduce unknown final-commit outcomes and enter read-only recovery. Explicit outcomes, sticky write quarantine, dirty-cache discard, last-acknowledged RAM rollback and visible remount status are implemented. The host regression proves either old or new complete media state after failed final flush; subsequent writes issue no device commands. Live reconciliation is not implemented.
  An October 10 recovery-consumer fix also handles both complete quarantine
  reports in the validation shell. A fresh-volume device-write failure now has
  a retained production VM regression for persistent mutation denial, readable
  RAM files and continued terminal service; see [storage evidence](docs/STORAGE.md).
  The independently observed ATA timeout cause remains unresolved.
- [x] **S1.2:** specify atomic visibility, acknowledged durability, cancellation and remount results separately. Inject cuts/errors before and after every logical write/flush, including the final commit record.
  [The storage contract](docs/STORAGE.md) separates synchronous acknowledgement, unacknowledged old/new recovery, pre-commit cancellation and read-only quarantine. The production seam exercises 176 before/after device-operation errors across writeback and writethrough.
- [x] **S1.3:** test torn/reordered/lost sectors, corruption of either/both generations, full storage, counter overflow and a second failure during repair/recovery. Preserve unreadable media; never silently format it.
  The original 606-image S1 corpus includes 176 reordered cuts, 44 silent losses, 21 corruption placements, 176 repeated repair failures, and full/counter/semantic cases. C2 adds 1,300 copy/move/editor commit-fault cases, bringing the corpus to 1,906 images; see [file-tool evidence](docs/FILE_TOOLS.md). Completely unreadable or contradictory media remain preserved/refused; physical controller faults are separate qualification.
- [x] **S1.4:** document device flush/FUA/cache assumptions and compare guest recovery with an independent host checker. Killing QEMU alone is not a full physical power-loss model.
  The [ATA/cache contract](docs/STORAGE.md) names FLUSH CACHE, writeback, no FUA and honest completion assumptions. An independent decoder checks each retained actual-production recovery image. This is a device model, not physical power-loss evidence.
- [x] **S2.1:** choose format growth in an ADR after comparing workloads, space amplification, RAM cost, recovery time, implementation/reuse/licensing cost and tooling. Do not select journaling, copy-on-write trees or littlefs by fashion.
  [ADR-0008](docs/adr/0008-bounded-littlefs-growth.md) selects a pinned littlefs candidate after a workload/cost comparison and [primary-source check](docs/research/2026-09-littlefs-format-decision.md). The ADR remains Proposed, so the selection is a scoped implementation direction, not an accepted storage contract. The optional provider core below implements that candidate; a guest runtime littlefs mount and complete S2.2/S2.3 qualification remain open.
- [ ] **S2.2:** support larger files/directories and streams with explicit quotas and partial-I/O semantics. Initial candidate tests: at least 1 MiB files, 1024 namespace entries and 255-byte complete paths; validate budgets before freezing C5.
  **Partial:** bounded file-stream writes now return the prefix fitting the current
  per-file quota, with zero-progress exhaustion, namespace exhaustion/reuse and
  before/after device-failure recovery tests. The current Ring 3 probe targets the 8 KiB format transition,
  independent live-file cursors, handle exhaustion before file creation and
  close/truncate/remove reuse. Empty handle I/O now validates authority and returns
  zero without a request, cursor change or device I/O, including at capacity.
  The [criterion checklist](docs/STORAGE.md#s22-acceptance-checklist) and
  [local execution record](docs/STORAGE.md#october-19-s22-close-out-execution-record)
  map retained tests and remaining implementation gaps; C1 supplies bounded byte
  streams.
  An [unmounted sector-callback prerequisite](docs/STORAGE.md#checked-growth-sector-callbacks-october-20)
  now implements partition/alignment checks, command budgets, quarantine and
  no-I/O disposal, with before/after faults on the shared production device seam.
  The [pinned provider core](docs/STORAGE.md#pinned-growth-provider-core-october-20)
  now compiles freestanding and runs host-backed littlefs volumes with 1 MiB
  files, 1024 entries and 255-byte paths, static caches, owner-bound file slots,
  no-I/O disposal and 92 sector-error schedules. It is optional and unmounted
  by the guest runtime. The [aggregate-quota slice](docs/STORAGE.md#global-growth-quotas-and-mount-recount-october-26)
  now enforces 1024 non-root entries and 32 MiB logical data, recounts on mount,
  admits short growth prefixes and reclaims only acknowledged truncations/removals.
  The [boot-local session volume](docs/STORAGE.md#session-volume) now supports
  1 MiB files and 1,024 entries under `/TMP`, with host tests for allocation,
  quota exhaustion, copying and reuse. GFS2 supports 1 MiB files sharing 2 MiB
  of persistent data within a 32-node VFS. Both volumes use 64-byte paths. Guest verification,
  durable provider routing, per-owner data/namespace quotas, independent
  growth-format recovery and reference-VM budget measurements remain open.
  The [retained execution record](docs/STORAGE.md#october-27-aggregate-quota-execution-record)
  includes the passing locked full gate on `a173c41`. This is Partial, with no
  unavailable external dependency claimed. See the [storage contract](docs/STORAGE.md#bounded-file-stream-quota-slice-s22).
- [ ] **S2.3:** implement atomic replacement/rename, metadata and filename policy, backup/export/restore, versioned migration and interrupted-migration recovery. Keep a read-only path for old GFS2 data.
  **Partial:** GFS2 v3 offline backup/export and read-only restore preserve
  validated images; C2 implements guest atomic file replacement/rename with
  authority/revocation and commit-fault tests, and C4 implements logical guest
  backup/restore. Versioned `select-data`/`run-selected` now bind a retained source
  and read-only recovery image, compare complete recovered namespaces and publish
  selection atomically, with repeated process-interruption/refusal/exhaustion tests.
  The [criterion checklist](docs/STORAGE.md#s23-acceptance-checklist) distinguishes
  this legacy recovery-selection prerequisite from migration; the
  [execution record](docs/STORAGE.md#october-20-s23-close-out-execution-record)
  retains the clean-commit full gate, 2,361 independently checked legacy images
  and native selected-image boots. A [source namespace manifest and bounds
  preflight](docs/STORAGE.md#offline-namespace-manifest-and-downgrade-preflight-october-20)
  now publish/verify exact path/kind/order/length/SHA-256 artifacts and enumerate
  every oversized legacy path/file/entry, with corruption, quota, cleanup and
  process-interruption regressions. The [retained execution record](docs/STORAGE.md#october-21-namespace-manifest-execution-record)
  identifies the clean-commit full gate and initial deadline failure/unchanged retry.
  A [separate-image offline importer](docs/STORAGE.md#offline-littlefs-import-candidates-october-26)
  now supplies a versioned candidate envelope, real cross-format population,
  embedded source manifest, read-only complete-tree/payload comparison and
  repeated publication-interruption/device-error tests. It does not activate
  the candidate; target reopen uses the same pinned provider. Richer persisted
  metadata, guest provider routing, independent target decoding/manifests,
  new-provider interrupted activation, actual downgrade conversion and broader
  migrated-media fault qualification remain open. The [execution record](docs/STORAGE.md#october-26-importer-execution-record)
  retains the passing locked full suite on the committed importer. Physical
  power-loss qualification requires a suitable device/power-cut fixture; missing
  runtime integration and full migration qualification keep this item Partial,
  not an externally blocked close-out.
  **December 27, host evidence only:** GFS2 v3-to-v4 migration keeps verified
  fallback generations, full-volume serial transfer covers v4, and offline
  tools upgrade, downgrade read-only and extract littlefs content to v3.
  Images written by mixed versions keep a stale-reader risk until migrated.
  Guest runs, littlefs activation, independent target decoding, richer
  metadata, downgrade of a modified volume and physical power loss stay open.
  Where this differs from the text above, this note is current.

## Stage 5.4E — Concurrent and production-oriented TCP

**Status: partial, not unstarted. Extension depends on R1 and C1 stream/authority contracts.**

- [x] Modern VirtIO/MSI-X, bounded concurrent passive streams, per-owner limits, readiness waits and selected loss/reordering/congestion tests exist on the VM.
- [ ] **N1.1:** maintain a requirement-to-test matrix for the declared TCP profile using RFC 9293 and companion timing/congestion specifications; identify valid unsupported features separately from malformed input.
  **Partial, local host evidence:** [TCP requirement matrix](docs/TCP_REQUIREMENTS.md)
  and [criterion checklist](docs/TCP_REQUIREMENT_CHECKLIST.md) index all 119 distinct
  RFC 9293 Appendix B IDs and RFC 6298/5681 algorithms. Bounded option walking,
  unknown-option continuation, bad-length rejection and unaligned options now have
  parser and production decoder regressions. MSS negotiation, ISN/lifetime rules,
  urgent processing and the remaining unchecked mandatory criteria are software
  gaps; indexing them does not supply conformance evidence.
  **December 27, host evidence only:** The [generated traceability
  table](docs/TCP_TRACEABILITY.md) binds all 119 identifiers across 25 topics
  to compiled tests or explicit gaps. MSS negotiation is implemented. ISNs use
  the CPU random source and refuse when it fails; CPUs without one still
  produce predictable ISNs. Urgent data and application-control criteria stay
  open. Where this differs from the text above, this note is current.
- [ ] **N1.2:** finish general byte streams, multi-segment flight/reassembly, sequence wrap, duplicate handling, simultaneous/half-close, reset, persist/zero-window, RTT/RTO, congestion and cancellation behavior.
  **Partial, local host evidence:** passive reassembly now holds arbitrary disjoint
  intervals within the existing 256-byte payload budget, retaining first arrivals,
  ordered FIN and a nonretreating advertised right edge across wrap/exhaustion.
  Queued and outstanding passive sends probe one owned byte and retain responsive
  zero-window peers through capped backoff; invalid/silent replies cannot buy lifetime.
  Active/compatibility regressions fix reset/ACK/FIN authority and explicit
  response-overflow failure. Earlier passive SRTT/RTTVAR and close evidence remains.
  Window growth now permits multiple outbound publications within the same
  128-byte queue, with cumulative ACK retirement, a shared oldest-byte timer,
  retry/Karn history and exact failure/cancellation cleanup. Timer-captured retry
  prefixes exclude younger publications until a full RTO has elapsed. Outstanding-flight
  zero-window contraction now preserves responsive persist, delayed-ACK lifetime,
  queued publication when an ACK reopens the window at the old deadline,
  and prior retry history ([criterion evidence](docs/TCP_REQUIREMENTS.md#n11n12-outstanding-flight-persist-2026-10-26)). See the
  [scoped flight evidence](docs/TCP_REQUIREMENTS.md#n11n12-bounded-outbound-publications-2026-10-26).
  Remaining: general segmentation/larger flights, simultaneous open/TIME-WAIT/tuple reuse,
  handshake/active timers, full RFC congestion behavior, active window/persist
  handling, broader nonzero shrink/update policy, general active streams/reliable close,
  and the unchecked RFC criteria. See the [current criterion evidence](docs/TCP_REQUIREMENTS.md#n11n12-follow-up-2026-10-21).
  Clean-source locked full `cargo xtask test` passed on `79714a7`, including 758
  kernel tests (100 transport cases), both network variants and 188 CPU/profile
  protection cases. The [retained run index](docs/evidence/n1-flight-followup/index.json)
  records the earlier temporary Cargo-cache failure and successful unchanged-source
  retry; [older evidence](docs/evidence/n1-followup/index.json) retains its original scope.
  These are implementation gaps, not an unavailable hardware or reviewer dependency.
  **December 27, host evidence only:** Simultaneous open, bounded TIME-WAIT,
  tuple reuse protection, active retransmission and persist timers, MSS
  segmentation, fast retransmit, sparse active reassembly and background FIN
  retry have host regressions. General active streams, larger sustained
  flights, full RFC congestion behavior, passive handshake timing, final-close
  errors and guest runs stay open. Where this differs from the text above,
  this note is current.
- [x] **N1.3:** prove fairness across different process owners, not only clients of one listener; stalled/malicious peers must stay inside per-owner memory, work, retry and lifetime budgets.
  **Implemented, retained local evidence:** combined exact-owner admission and
  memory quotas, shared receive/admission work limits, bounded rotating SYN,
  handshake and stream service, retry/idle cleanup and simultaneous active/passive
  dispatch pass host and native independent-owner checks. All [criteria](docs/TCP_OWNER_FAIRNESS.md)
  have [retained evidence](docs/evidence/n13-n14/index.json), including a clean
  locked full regression on `c8bc2d3`. Scope is the documented bounded TCG profile;
  upstream delivery under saturated links and general concurrent active streams
  remain outside this result.
- [x] **N1.4:** use scripted wire/application/timing cases, packet capture and retained failure seeds. Include loss, delay, corruption, duplicate ACK/data, slow readers, peer death and exhaustion.
  **Implemented, retained local evidence:** fixed seeds `0x54130001`–`0x54130006`
  and generated seeds `0x54140000`–`0x5414003f` cover the named faults, exhaustion,
  reclamation and admission-starvation controls. All 70 [per-seed captures](docs/evidence/n13-n14/closeout/host-captures.json)
  are retained alongside [native NIC capture and fragmented request witnesses](docs/TCP_OWNER_FAIRNESS.md).
  The 6,400-round campaign completes 25,600 stream lifecycles; the [clean full run](docs/evidence/n13-n14/closeout/full-result.json)
  passes on `c8bc2d3`. Synthetic scheduler time and QEMU capture timestamps do not
  establish multi-day soak or hardware latency qualification.
- [x] **N1.5:** establish throughput/latency/CPU/memory/queue baselines before multiqueue, offloads, larger windows or alternative congestion algorithms become defaults.
  **Implemented, retained local baseline:** three measured-release samples and three same-image/fresh-disk fault samples cover bounded UDP/TCP throughput/latency, host CPU, guest frame/static-memory and observed queue counters. The [criterion map](docs/PERFORMANCE.md#close-out-criteria-and-evidence-map) and [raw index](docs/evidence/c5-performance/README.md) preserve precise TCG profiles, spread and rejected attempts. The [full regression](docs/evidence/c5-performance/full-result.json) passes on clean `10d6069`; bulk saturation and hardware performance are outside this baseline.

Network methods and specification revisions: [network/hardware research](docs/research/2026-09-network-hardware.md).

## Stage 5.5 — IPv6 dual stack

**Status: partial; control-plane and bounded kernel UDP/AAAA foundations have local evidence; application/host completeness remains open.**

- [x] Advertised-prefix configuration, DAD, selected neighbor/control validation and router echo have reference evidence.
- [ ] **N2.1 — Partial, host evidence:** connected UDP6 sockets with typed handle authority, native `dns6` A/AAAA lookups and leased RDNSS configuration now join the earlier kernel endpoints and the [retained native AAAA run](docs/evidence/n2-icmp-dns/README.md) over IPv4 UDP on `c210c73`. Remaining: guest execution of UDP6, IPv6 TCP, dual bind and broader address selection. See [bounded contract](docs/IPV6.md) and [ADR-0029](docs/adr/0029-ipv6-udp.md).
- [ ] **N2.2 — Partial, host evidence:** bounded on-link neighbor and prefix caches, sequential renumbering, randomized reachability timers, rate-limited closed-port errors and exact-path PMTU feedback now join the earlier router, RA and lease behavior ([retained evidence](docs/evidence/n2-router/README.md), [ICMPv6 errors](docs/evidence/n2-icmp-dns/ipv6-host.txt)). Remaining: full peer NUD, overlapping renumbering, general PMTU, live RA qualification and declared-node conformance. See [criterion checklist](docs/IPV6.md#n2-acceptance-checklist-and-retained-evidence-map).
- [ ] **N2.3 — Partial, host evidence:** frame and state-machine tests cover IPv4-only, IPv6-only and dual-stack setup, UDP and leased DNS6 exchanges, with exhaustion, malformed input, expiry, cancellation, live RA withdrawal and recovery. Remaining: native single-family boots and the application, expiry, conflict and recovery matrices. See [evidence scope](docs/IPV6.md#evidence-and-remaining-work).
- [ ] **N2.4 — Partial, host evidence:** the [address identifier policy](docs/IPV6.md#address-identifier-and-privacy-policy) now uses entropy-backed identifiers with rotation. A CPU without entropy still falls back to a MAC-derived identifier. Remaining: persistence across reboots, DHCPv6 and multiple routers.

A router echo does not close these gates. `net` is a configuration diagnostic,
not evidence of Internet or TLS connectivity.

## Stage 6 — Security, identity, and trusted distribution

**Status: partial SEC1/SEC2 and offline host SEC4/SEC5 slices; other gates planned beyond current capability/protection foundations. Required before corresponding hardened, sensitive-data or network claims.**

- [ ] **SEC1:** define attacker/firmware/device/CPU assumptions; audit cross-process, filesystem, service and network authority. Native spawn should grant only explicit capabilities.
  Partial: [criterion/evidence map](docs/SECURITY.md#sec1sec2-acceptance-checklist-and-evidence-map) retains threat assumptions, exact socket requests, READ-only call-63 sandbox/stdio grants and live VFS revalidation with denial, replay, wakeup and cleanup tests. Supervised services now select a default-deny endpoint-only profile with [retained host/TCG evidence](docs/evidence/sec1-service-authority/README.md): 1,960 denied calls, explicit endpoints, queue exhaustion, replay denial and cleanup. Legacy call-55/other developer launches still expose ambient authority; their migration, general delegation/egress and broader hostile-workload campaigns remain. Blocked: independent review requires an independent reviewer.
  **December 27, host evidence only:** Launch profiles deny by default, call
  55 is restricted, file delegation is attenuated and a 64-case hostile
  authority campaign passes. Guest compatibility, mixed-pressure testing,
  destination restrictions and independent review stay open. Where this
  differs from the text above, this note is current.
- [ ] **SEC2:** provide cryptographic entropy/reseed policy, local user/service/session identity where supported, permissions, attenuated delegation, sandbox profiles and resource limits.
  Partial: CPU-seeded ChaCha20 [entropy/reseed policy](docs/SECURITY.md#cpu-seeded-cryptographic-entropy), a default-deny READ sandbox, attenuated stdio/directory grants and continuing handle/mapped-leaf ceilings have scoped tests and a [retained criterion map](docs/SECURITY.md#sec1sec2-acceptance-checklist-and-evidence-map). Authenticated user/service/session permissions, general delegation/writable profiles, crypto consumer migration and wider resource/egress qualification remain software work. Blocked: physical entropy-source qualification needs a named x86_64 CPU/microcode platform; this ARM host provides only TCG emulation. No hardened claim or full close-out.
  **December 27, host evidence only:** Writable sandboxes, per-process storage
  and egress budgets, local permission checks and entropy-backed protocol
  identifiers have host tests. Storage budgets last for a process lifetime
  only. Authenticated users, durable ownership quotas, CPU budgets and
  physical entropy qualification stay open. Where this differs from the text
  above, this note is current.
- [ ] **SEC3:** integrate maintained reviewed TLS 1.3/crypto in userspace after streams, entropy, trust and time exist. Test hostname/path/signature/expiry failures; no plaintext downgrade for credentials, updates or personal data.
- [ ] **SEC4:** define trust-root provisioning, versions/expiry, key rotation/revocation, target compatibility and persistent anti-rollback state. Evaluate a maintained TUF implementation; signatures alone do not establish an update system.
  **Partial:** the [offline host slice](docs/TRUSTED_UPDATES.md) uses pinned
  `tough` for TUF verification, out-of-band root pins, expiry/rotation and
  persistent role/time/release state. Sequential roots now publish durable
  clock/key-reset checkpoints before successor reads, with SIGKILL/revocation
  tests. Shipped roots/key custody, non-root per-role interruption checkpoints,
  independent conformance review, guest time and protected anti-rollback anchors remain open.
  **December 27, host evidence only:** Timestamp, snapshot and targets roles
  now have durable checkpoints with interruption tests, and signed boot
  envelopes are bounded and admitted. Only test keys exist. Shipped roots,
  production custody, conformance review, trusted guest time and protected
  rollback anchors stay open. Where this differs from the text above, this
  note is current.
- [ ] **SEC5:** separate download, verification, installation, activation and boot-health confirmation; test interruption at each step and retain an authorized recovery path. A/B images are a candidate, not a mandated layout.
  **Partial:** the same host slice implements durable inactive-slot installation,
  pending activation, one attempted boot, exact health tokens and authorized
  recovery, with signed-input, 2-of-3 quorum and provisioning/publication-interruption
  tests. Real SIGKILL matrices now cover provisioning, sequential roots, lifecycle
  publication/cleanup and owned metadata-cache reclamation, including interrupted
  cleanup at sequence exhaustion. Actual guest A/B boot selection,
  block/image-envelope admission, authenticated health, guest boot/failure/recovery
  and physical power-cut qualification remain open; the host model
  does not update a guest.
  [Retained execution](docs/evidence/sec4-sec5/README.md) passes the complete locked
  regression on clean root-durability commit `f3c3099`. Cache follow-up `2ee6382`
  passes 148 xtask and 759 kernel host tests; two locked full attempts stop at the
  unchanged TCG serial-input readiness deadline. Those branch attempts remain
  incomplete; the later [merged full regression](docs/MERGED_DF_DJ_AUDIT.md#combined-source-execution-and-fixes)
  passes on clean `9b7313a`, including the update interruption tests.
  **December 27, host evidence only:** The host exports an ESP and the UEFI
  loader selects A/B images with one attempted boot, health confirmation,
  fallback and authorized recovery. The loader checks hashes, not signatures,
  and trusts whoever can write the ESP. No guest has executed it.
  Authenticated health, firmware persistence and physical power cuts stay
  open. Where this differs from the text above, this note is current.
- [ ] **SEC6:** publish unsafe/threat review, dependency/provenance inventory, supported versions, response policy and mitigation limits. Secure/measured boot, secrets storage and IOMMU claims require their own implementation and hardware evidence.
  **December 27, host evidence only:** The [dependency
  inventory](docs/RELEASE_DEPENDENCIES.tsv), response policy, supported
  versions and mitigation limits are published in the [console release
  profile](docs/CONSOLE_RELEASE.md). Independent review and candidate
  attestation stay open. Where this differs from the text above, this note is
  current.

An explicitly offline, developer-built console milestone need not ship TLS, multiuser
login or automatic update clients. That exclusion must remain visible in its profile;
it cannot be used to market untrusted-network or sensitive-data readiness.

## Stage 7 — Stable application and service platform

**Status: SDK demonstration, bounded installed native utilities, runtime byte streams and kernel service supervision delivered; console platform partial. Capability-explicit spawn has local runtime evidence. R2/R3 are the immediate product path.**

### C1 — Native application, memory and stream contracts

- [x] An SDK example builds outside the repository, checks ABI compatibility, executes in Ring 3 and is reclaimed.
- [x] Define native capability-explicit spawn with executable reference, arguments, optional environment, working-directory authority, stdin/stdout/stderr and resource budget. Validate the whole request before making the child runnable.
  **Implemented, local evidence:** the
  [criterion checklist and close-out record](docs/NATIVE_SPAWN.md#acceptance-checklist-and-evidence)
  map every field and publication requirement to retained tests. ABI 19 optional
  call 63 copies a complete versioned request before deferral, resolves trusted
  executable/READ-directory objects, and coordinates private construction,
  process-handle reservation, owned startup delivery and atomic stdio moves.
  The persistent pool and existing exit/fault/kill/supervisor hooks revoke granted
  streams and reclaim private frames. The real manager/Ring 3 gate covers ten physical allocation cutoffs,
  late startup failure, slot/handle exhaustion, cancellation/replay, exact startup
  bytes, peer closure and six independently built utility stdin/scoped-file runs
  with forced backpressure. Complete `cargo xtask test` passed on clean `8394c96`;
  [97 passing manifests and exact proof pointers](docs/NATIVE_SPAWN.md#october-20-close-out)
  retain the named VM profile and hashes. Budgets cover initial construction;
  continuing charges and mutable-file execution remain outside this contract.
  The [fresh merged-source audit](docs/VERIFICATION.md#october-20-babbbc-merged-acceptance-and-roadmap-audit)
  separately qualifies the combined C1/C3 source and ABI assignments.
- [x] Add owned userspace heap/mapping growth and bounded accounting; publish an ABI/image compatibility policy and deterministic unsupported-version errors.
  **Implemented, local evidence:** [owned heap](docs/USER_HEAP.md) adds map/unmap
  calls, a 32-page per-process ledger under the existing 64-frame owner quota,
  rollback and cleanup wiring, plus exact ABI/layout/feature negotiation.
  Host regressions, all 32 real allocation-failure positions, foreign/unowned
  and double unmap, zeroed reuse and Ring 3 exit cleanup pass on `6dc52d6`.
  Compatibility is experimental and exact-version; boot/SDK ELF still has no
  trusted version note. Mutable-storage executable loading and sustained pressure
  remain open; explicit-spawn integration has its separate evidence above.
- [x] Add bounded streams with partial I/O, readiness, EOF, broken-peer errors, cancellation and close. Keep structured message/handle transfer separate where useful.
  **Implemented, local evidence:**
  The [stream acceptance matrix](docs/STREAMS.md#acceptance-checklist-and-retained-evidence)
  maps every criterion to host regressions and the required `USER_STREAMS_READY`
  Ring 3 proof. ABI 19 optional calls 56–61 expose bounded creation, copy-atomic
  partial I/O, scheduler readiness, typed exclusive grants and cancellation;
  process exit/fault/kill and supervised cleanup revoke ends before registry
  clearing. Exhaustion, invalid buffers/authority, close while parked and stale
  reuse have retained tests and exact resource baselines. The complete
  [merged-source suite and criterion audit](docs/VERIFICATION.md#october-19-acadae-merged-acceptance-and-roadmap-audit)
  pass on clean `7126668`, including the real Ring 3 stream fixture. Structured
  endpoint messages remain separate. Spawn stdio integration and shell
  pipeline/prompt-return workflows have separate C1/C3 evidence.
- [x] Launch at least three independently built useful programs from storage. Test invalid ELF/ABI, every construction failure, stale/wrong-rights handles and cleanup of all intermediate resources.
  **Implemented, local evidence:** the [criterion checklist and failure matrix](docs/STORED_PROGRAMS.md#acceptance-checklist-and-evidence)
  map every requirement to retained tests. Independently exported/offline-built
  HEAD, WC and HEX launch from the boot-disk initrd through executable/lifecycle
  handles. Actual debug/release commands require exact output and reclamation;
  invalid ELF/ABI, stale/foreign/wrong-rights authority, exhaustion, canceled and
  forged completions, all ten physical allocation cutoffs per image, late startup
  copy failure and unpublished rollback have direct coverage. The full
  `cargo xtask test` passes on clean `d79a63f`; the [close-out record](docs/STORED_PROGRAMS.md#october-19-c1-close-out)
  retains 94 manifests, checked artifact hashes and exact serial pointers.
  This closes the installed boot-disk program criterion. Full explicit-spawn
  coordinator integration has separate evidence above; mutable-file loading
  remains open. No remote CI or broader C1 qualification is claimed. The [fresh merged-source
  audit](docs/VERIFICATION.md#october-19-aoapaq-merged-acceptance-and-roadmap-audit)
  verifies every criterion on clean `f89c9bd` with retained passing tests.
- [x] Define supervised process groups, service discovery, restart budgets and recovery-console availability; a failed service or restart storm must not destroy unrelated authority.
  **Implemented, local evidence:** the [acceptance checklist](docs/SERVICE_SUPERVISION.md#acceptance-checklist)
  maps every criterion to retained tests and run artifacts. A real process-manager
  backend constructs independent groups, delegates typed endpoint sends, cancels
  exact pending work and preserves the live console's owned resources. Runtime
  dispatch enforces rolling restart limits and backoff. Ring 3 exit/fault storms,
  peer authority/queued-message preservation across shell replacement, all 20
  two-member allocation cutoffs and console commands during/after exhaustion and
  allocation denial pass. Full `cargo xtask test` passed on clean `a5b5eda`;
  [run keys and hashes](docs/SERVICE_SUPERVISION.md#retained-run-index) include
  normal images and actual shell-OOM recovery. This fixed kernel service contract
  adds no userspace management syscall; broader authority policy remains separate.
  The [fresh merged-source audit](docs/VERIFICATION.md#october-19-aoapaq-merged-acceptance-and-roadmap-audit)
  verifies every criterion on clean `f89c9bd` with retained passing tests.

Static native ELF programs are the starting point. POSIX conformance, `fork`, a C
library, shared libraries and dynamic linking are optional later compatibility
choices, not prerequisites for GenOS's own launch/stream model.

### C2 — Terminal input and command execution

- [x] Normal output is quiet; `help` respects the 80-byte ABI limit; `clear`, files/jobs and `mem` have visible transcript tests.
- [x] Separate byte/escape decoding, bounded line editing, shell parsing and foreground input ownership. Cover cursor/delete/home/end, history, completion, cancellation, paste, long input and invalid/incomplete sequences.
  The serial decoder, Ring 3 editor and plain command classifier are separate production modules; keyboard delivery checks the console owner. Host tests and [ten committed-source QEMU editing cases](docs/VERIFICATION.md#september-23-terminal-input-gate) cover the named controls, bounded paste and failure cases. This remains a limited ASCII shell, not full job control or POSIX syntax.
- [x] Add `cd`, `pwd`, relative paths, quoting/escaping, general named launch and exit-status reporting. Enforce directory confinement below the shell; text normalization is not authority.
  **Implemented, local evidence:** the [C2 acceptance checklist](docs/TERMINAL.md#c2-command-execution-acceptance-checklist)
  maps every criterion to host tests and fresh clean `7126668` debug/release
  transcripts plus allocation-failure/cleanup evidence. Kernel-owned root/cwd
  and validated directory capabilities enforce traversal independently of quoting. Arbitrary
  immutable installed APP names support `NAME PATH` and `run NAME PATH`, one
  path argument, built-in precedence and child statuses; an unlisted installed
  name exercises launch, rejection, exhaustion, reaping and exact frame recovery.
  Mutable-storage ELF loading and executable search paths remain broader
  [application-platform work](docs/STORED_PROGRAMS.md), not claimed here.
  The complete [merged-source suite and skeptical audit](docs/VERIFICATION.md#october-19-acadae-merged-acceptance-and-roadmap-audit)
  pass with retained local manifests and transcripts. Earlier deadline failures
  remain recorded; no remote-check pass is claimed.
- [x] Define encoding, filename comparison and safe display of control bytes. Data display must not inject terminal controls, alter pending input or execute commands; prompt ownership must remain clear after background output. A limited initial encoding profile must be documented.
  [TERMINAL.md](docs/TERMINAL.md) defines printable ASCII and case-insensitive ASCII filenames. Console admission and the final serial data sink replace controls/non-ASCII; a committed-source [interleaving fixture](tools/test_terminal_interleave.py) proves an ESC/CR background payload cannot clear the screen or submit a partly typed command, and that the prompt is redrawn before Enter.
- [x] Build copy, atomic move/rename, text viewing/editing and diagnostics around real storage/stream interfaces. Add `ping`/DNS tools when a reviewed network interface exists; the ABI's existing test `ping` is not ICMP.
  **Implemented, local evidence:** the [complete criterion checklist](docs/FILE_TOOLS.md#acceptance-checklist-and-retained-evidence)
  maps copy, atomic file move/replace, ASCII line editing, sanitized viewing,
  storage/memory/network diagnostics, interactive DNS and real ICMP echo to
  retained host, fault-corpus and guest evidence. The [close-out execution record](docs/FILE_TOOLS.md#october-20-c2-close-out-execution-record)
  identifies clean `1e36fdc`, its passing complete `cargo xtask test`, normal
  debug/release command transcripts and 1,560 file-tool fault cases independently
  decoded within 2,361 images. Owned DNS/ICMP requests have bounded packet/time
  budgets, exact authority, negative/exhaustion/cancellation and cleanup proofs.
  The documented 1 MiB/32-node/ASCII and bounded DNS/IPv4 echo profiles apply;
  ABI call 0 remains a constant-reply test. The [fresh merged-source audit](docs/VERIFICATION.md#october-20-babbbc-merged-acceptance-and-roadmap-audit)
  retains passing command and fault-corpus evidence. No remote integration is claimed.

### C3 — Composable jobs and scripts

- [x] Implement redirection and multi-stage pipelines after C1 streams; define pipeline exit status and partial-failure cleanup.
  **Implemented, local evidence:** the [criterion matrix](docs/PIPELINES.md#acceptance-checklist-and-retained-evidence)
  maps active one-to-three native stages, atomic stream startup, real VFS
  input/truncate/append, visible last-stage status and partial-launch cleanup to
  permanent regressions. The [close-out record](docs/PIPELINES.md#october-20-c3-close-out)
  retains the complete clean `6af5440` `cargo xtask test` pass, exact normal and
  validation transcripts and artifact hashes. Existing process/stream/image
  budgets remain unchanged; the four-stage cooperative component is separate.
  The combined ABI assigns pipelines feature 32/call 64, preserving full spawn
  at feature 16/call 63. The [fresh merged-source audit](docs/VERIFICATION.md#october-20-babbbc-merged-acceptance-and-roadmap-audit)
  qualifies these assignments and both pipeline criteria on the combined source.
- [x] Prove transfers larger than every pipe buffer with slow/early-exiting consumers, peer death and cancellation while blocked; the prompt must return without deadlock.
  **Implemented, local evidence:** the [criterion matrix and transcripts](docs/PIPELINES.md#acceptance-checklist-and-retained-evidence)
  prove exact 512-byte transfer through four 32-byte pipes with a one-byte slow
  consumer, three-byte early exit, actual exit/fault after observing blocked
  neighbors, two scheduler-blocked wait cancellations and partial launch failure
  at every position. Both normal and validation workflows pass 106 ordered steps
  on clean `6af5440`, with fresh prompt commands, no jobs and exact frame
  baselines after every case; independent GFS2 decoding verifies saved bytes.
- [x] Add foreground/background ownership, whole-pipeline interruption and bounded job records; restore the terminal when a process exits or dies after changing its mode.
  **Implemented, local evidence:** the [criterion checklist](docs/JOBS.md#acceptance-checklist-and-retained-evidence)
  maps each clause to a guest boot on the reference environment. The history
  below is superseded by the December 27 note at its end. The checklist also
  retains the bounded cooperative record/mode tests. The [native interruption slice](docs/JOBS.md#native-foreground-interruption)
  adds authenticated, bounded Ctrl-C delivery without a parked shell input call,
  actual pipeline-child cancellation/kill/reap, lifecycle latch cleanup and
  negative/exhaustion/reuse tests. Full `cargo xtask test` passed on clean
  merged `dd4a4f0`; the [merged audit](docs/VERIFICATION.md#october-20-bdbebf-merged-acceptance-and-roadmap-audit)
  retains both 122-step QEMU modes, prompt return and exact frame baselines.
  The [native console mode slice](docs/JOBS.md#native-console-modes) adds a real
  authenticated serial mode API/backend and actual console-owner exit/fault/kill
  restoration, nonce input and exact frames. Full `cargo xtask test` passed on
  clean `e29031f`; the [tracked execution record](docs/JOBS.md#october-20-21-console-mode-execution-record)
  retains normal mode, manager and both pipeline transcripts plus the full result.
  The [resumable native runner](docs/JOBS.md#resumable-native-pipeline-runner)
  now retains pipeline handles/I/O state between bounded turns, with explicit
  cancellation, cumulative deadlines, partial acknowledgements and cleanup tests.
  Both 122-step normal/validation native pipeline workflows pass on clean
  `f62220c`. That branch's full attempt stopped at the existing 30-second
  serial-startup gate; the clean original base reproduces that failure, retained
  in the execution record. The later [merged full suite](docs/MERGED_DF_DJ_AUDIT.md#combined-source-execution-and-fixes)
  passes on clean `9b7313a`, including both 122-step pipeline modes. The normal shell now supports one [background pipeline](docs/JOBS.md#normal-shell-background-pipelines)
  with `bg`, `jobs`, `fg` and `cancel`. Guest verification, authenticated group membership,
  input/mode delegation, background-preserving interruption and delegated
  mode-owner exit/fault/kill restoration with live siblings remain open. These
  are implementation dependencies available here; the item remains Partial.
  **December 27, reference guest evidence:** The shell retains two background
  pipelines with monotonic IDs, delegates foreground input under
  authentication, restores the mode after exit, fault or kill, and cancels a
  whole pipeline while background work continues. Normal, jobs and validation
  boots pass on clean `58b604d6` with exact frame baselines
  ([transcripts](docs/evidence/december-27-reference-boots/README.md)). Where
  this differs from the text above, this note is current.
- [x] Add a small documented scripting language, startup/configuration handling and actionable errors. Do not advertise shell syntax without the corresponding execution semantics.
  **Implemented, local evidence:** the [criterion checklist](docs/SCRIPTING.md#acceptance-checklist-and-retained-evidence)
  maps the full bounded language, active `source`, optional startup/cwd
  configuration, actual command statuses and path/line errors to host tests and
  ten normal/validation QEMU cases at clean merged `6be6680`. Retained manifests/transcripts:
  `build/scripting-evidence/1792431717037939000/`. The [full suite and skeptical audit](docs/VERIFICATION.md#october-19-alaman-merged-acceptance-and-roadmap-audit)
  pass on the same source. Cases include malformed and
  unreadable startup, startup runtime failure, line/work exhaustion, repeated
  handle cleanup, exact frame recovery and subsequent prompt commands. Both
  static shell images fit the unchanged RX/RW budgets with all probes retained.

### C4 — Session, shutdown and recovery

- [x] Implement guest `exit`, shell/session restart, shutdown and reboot with privilege checks, bounded service stopping, storage draining and explicit failure outcomes.
  **Implemented, local evidence:** the [criterion checklist](docs/GUEST_POWER.md#acceptance-checklist-and-retained-evidence)
  maps every criterion to production host tests and native probes. Full
  `cargo xtask test` passed on clean merged `dd4a4f0`; the
  [retained audit](docs/VERIFICATION.md#october-20-bdbebf-merged-acceptance-and-roadmap-audit) indexes exit/replacement,
  exact supervisor privilege, three-service exhaustion/cleanup and exact frame
  baselines. Four power cases require ordered cleanup/drain, actual QMP guest
  shutdown/reset, reboot restoration of guest-written bytes, absent storage and
  final ATA flush EIO into usable inspection/export. Unsupported/unresponsive
  platforms and device-reset exhaustion have bounded host fault tests. Power is
  scoped to reference Q35/ICH9; call 66/feature 128 remains distinct from console
  interruption at call 65/feature 64. No physical power-loss guarantee is claimed.
- [x] Provide a functional serial recovery parser for inspection, read-only mount/export, backup/restore and authorized repair. Do not depend on graphics or the normal shell surviving.
  **Implemented, local evidence:** the [criterion checklist and protocol](docs/SERIAL_RECOVERY.md#acceptance-checklist)
  map independent UART inspection, atomic read-only mount, exact file export and
  checksummed logical-volume backup/upload/restore to production tests. The
  [merged audit](docs/VERIFICATION.md#october-20-bdbebf-merged-acceptance-and-roadmap-audit) retains four passing
  native transfer cases, shell exhaustion and shell-fault/allocation-failure
  fallback. One-use local-console grants admit restore/repair; fresh physical
  read-only-policy admission, complete validation and alternate-slot publication
  preserve the selected source. Host tests cover malformed/cancelled/replayed
  uploads, every read/publication failure, exhaustion and cleanup. This is the
  bounded GFS2 VM profile: restore requires an existing valid media snapshot;
  raw-image copying and blank-volume initialization use offline tools. Ordinary
  mutation authority remains sealed after recovery.
- [x] Test a failed shell, failed optional service, damaged configuration, unavailable device, failed flush and interrupted recovery; return to a usable documented state.
  **Implemented, local evidence:** the [failure checklist](docs/SERIAL_RECOVERY.md#c4-failure-acceptance-checklist)
  and [merged audit](docs/VERIFICATION.md#october-20-bdbebf-merged-acceptance-and-roadmap-audit) map every failure
  to usable commands or independent inspection/export on clean `dd4a4f0`.
  Native proofs cover Ring 3 UD2/restart exhaustion, replacement allocation
  failure, optional-service exit/fault/restart storms with peer authority and live
  console, malformed/unreadable/runtime-failing startup files, absent storage/NIC
  and actual final ATA flush EIO. Interrupted guest restore/repair requires unknown
  outcome diagnostics, preserved prior bytes, fresh authorization/retry/remount
  and independent post-stop snapshot selection. A host stop during partial upload
  followed by a new boot preserves the complete source. Full `cargo xtask test`
  passed with all these cases and all 52 CPU protection probes. These are
  reference-VM absent-device/flush/interruption proofs, without hot-removal or
  physical power-loss qualification.
- [x] Keep QEMU host controls separate from guest shutdown. Exiting the emulator is not a guest durability guarantee.
  [Terminal instructions](docs/TERMINAL.md) identify Control+A then `x`, window close, QMP quit and harness termination as host stops without durability semantics. The malformed-ELF harness separately requires a QMP `guest-shutdown` event; the first C4 item's [guest power gate](docs/GUEST_POWER.md) additionally requires ordered cleanup/drain and reboot persistence.

### C5 — Stable console reference acceptance

**Status: Partial.** The workflow and eight-application floor have implemented
local evidence below; the remaining targets are unexecuted as a complete
qualification. Freeze the
profile and numeric budgets before the candidate run; changing a target requires
rationale and retained earlier failures. These are GenOS engineering targets, not
thresholds supplied by a standard or proof that no defects remain.

- [ ] R1, S1/S2 and C1–C4 pass; publish the exact supported storage/network/encoding/security profile and all excluded capabilities.
- [x] Demonstrate an end-to-end workflow: boot, edit/cancel commands, create a project, edit/save/reopen files, launch native programs, pipe data, cancel a stuck workload, recover the shell, reboot and verify durable bytes.
  Implemented, local evidence: the [criterion-to-evidence checklist](docs/CONSOLE_WORKFLOW.md#acceptance-checklist-and-evidence-map)
  maps native pipelines, cancellation, shell replacement, QMP-proven guest reboot
  and independently decoded saved bytes to tracked raw records. The complete
  `cargo xtask test` passed clean source `852c7f1`; see the
  [execution record](docs/CONSOLE_WORKFLOW.md#close-out-execution-record).
- [x] Exercise at least eight application processes plus the shell within the 512 MiB reference workload; publish actual configurable quotas. This is a workload floor, not an architectural ceiling.
  Implemented, local evidence: nine global process slots/eight child records,
  kernel-enforced per-owner admission quota 0..8, eight distinct live native
  children in one process snapshot while the shell responds, excess/shrink/reap
  rejection and exact cleanup frame recovery. The [actual quotas](docs/CONSOLE_WORKFLOW.md#actual-quotas)
  and [full-suite workload evidence](docs/CONSOLE_WORKFLOW.md#close-out-execution-record)
  retain the 512 MiB one-CPU TCG proof; held children do not establish a busy-app
  or sustained/soak result.
- [ ] Complete 1000 fresh boots; at least 10000 launch/exit/fault/kill/reap cycles in sustained runs; and a 72-hour mixed terminal/storage/process workload on one boot.
  **December 27, host evidence only:** Resumable `cargo xtask qualify`
  workloads exist for boots, lifecycle, pressure and the 24-hour and 72-hour
  runs, with host rejection tests. None has run on this revision. Where this
  differs from the text above, this note is current.
- [ ] Require zero unexplained reset, hang, mixed committed state, authority leak or post-warmup unbounded resource growth. Use exact resource baselines and bounded-cache explanations, not aggregate “looks stable” logs.
- [ ] Run the storage failure/recovery matrix independently of normal workloads, plus the applicable network/device matrix. Successful writes survive remount under the stated device fault model.
- [ ] Measure cold/warm boot-to-input-ready, idle CPU/wakeups/memory, input/command latency, syscall/process/stream/storage cost and worst observed IRQ-masked time. Publish raw samples, spread and correctness results; freeze budgets from evidence rather than inventing performance wins.
  **Partial, implemented with local evidence:** the [criteria and results](docs/PERFORMANCE.md) retain three cold/warm measured-release samples, checked workload costs, idle resources, network baselines, raw data/spread and evidence-derived budget proposals. Remaining local implementation: instrument complete raw CLI, already-masked and assembly IF-off spans; callback maxima do not cover them. A later candidate must evaluate predeclared acceptance budgets. This is not a KVM/hardware dependency; full C5 qualification remains open.
  **December 27, host evidence only:** Collection now covers idle polling
  time, dispatch wakeups and enclosing masked intervals, and a run can reject
  a declared budget. Guest samples and an accepted budget stay open. Where
  this differs from the text above, this note is current.
- [ ] Have an independent clean environment reproduce the candidate image/workflow and complete Stage 10's independent console release checklist. Use a dedicated test environment capable of the required uninterrupted soak; the current 180-minute scheduled job cannot establish a 24/72-hour run.
  The 180-minute limit above records the original acceptance checklist.
  The repeated-boot job now allows 300 minutes for 125 batches of eight VMs.
  The 24-hour and 72-hour workloads still require a dedicated environment.

## Stage 8 — Modern hardware, SMP, and power management

**Status: bounded modern VM profiles have retained local evidence; physical hardware and runtime SMP expansion remain planned.** These are
separate profiles, not a demand to implement every device before the first VM console.

- [x] **H-VM:** define modern VirtIO block/network/console profiles and device interfaces. Pin a reviewed specification revision and negotiated features; legacy ATA/PIC paths remain explicitly labeled until replaced and proven.
  **Implemented, local evidence:** the [criteria/evidence map](docs/VIRTIO_PROFILE.md)
  and [hashed close-out index](docs/evidence/hvm/closeout-index.json) cover VirtIO
  1.2 CS01, exact feature masks, bounded split queues, shared PCI/BAR/mapping
  admission, same-owner bounded restart and logical removal. Host tests cover
  malformed completions, feature/refusal/reset exhaustion, sticky startup reset
  failure, acknowledged console scrub, cleanup and denied reuse. The complete
  locked suite passed on clean unchanged `a6693a3`, including all five committed-source
  TCG cases: block read/write/flush, distinct console byte challenges, network
  TX/RX across restart/removal and faulted startup. [Retained result](docs/evidence/hvm/full-a6693a3/result.json).
  ATA PIO/PIC remain labeled legacy. Physical hotplug, general DMA reclamation
  and hostile/noncoherent devices belong to separate gates; no remote integration
  or migration of the ordinary filesystem/interactive console is claimed.
- [ ] **H-DMA (partial):** existing VirtIO-net permanent lifetime/quarantine now adds fixed-direction descriptor checks, idle TX used-index admission, completion acquire ordering and one-shot startup reset admission. Local host tests cover malformed descriptors/indices, coalesced/lost interrupts and repeated reset denial, including late zero after unknown reset. See [DMA ownership](docs/DMA_OWNERSHIP.md). H-VM retains bounded same-owner live stop/reset/restart and logical removal on trusted TCG devices. Faulted device-DMA visibility/quiescence, physical removal, general DMA reclamation and physical/noncoherent platform qualification remain open.
- [ ] **H-PC:** choose one physical x86_64 machine after a discovery report; implement its ACPI/APIC/MSI-X, storage and input path, with NVMe/xHCI as target interfaces. Record firmware and device revisions, timeout/flush/reset and recovery outcomes.
- [ ] **H-SMP (partial):** non-default `smp-park` image implements bounded ACPI MADT discovery, targeted INIT-SIPI-SIPI startup, private AP stacks/GDT/TSS/IDT/state and acknowledged terminal parking. See [AP parking and SMP design](docs/SMP_PARKING.md) for the separate two/four-CPU test profile and retained evidence. R1 remains one admitted runtime CPU. Run queues, runtime synchronization, acknowledged TLB shootdowns and concurrent mapping/lifecycle/delayed-acknowledgement reuse tests remain open; AP scheduling is disabled.
- [ ] **H-IOMMU:** implement and verify the selected DMA-isolation policy before claiming containment against untrusted devices; document trusted-device assumptions until then.
- [ ] **H-POWER:** add supported idle states, shutdown/reset, then suspend/resume, thermal/battery and hotplug/error behavior as separate hardware workloads. Preserve storage and ownership through failures.

[Research](docs/research/2026-09-network-hardware.md) recommends VirtIO for the VM,
but does not certify a driver by name. The inspected VirtIO 1.2 document is CS01;
the existing 1.3 link identifies CSD01, a draft. Feature-specific revision/status
must be recorded. UEFI 2.11 and ACPI 6.6 are research baselines, not new support claims.

## Stage 9 — Userspace graphics and product experience

**Status: deferred until R3 and the required application/security/device contracts.**

- [ ] Userspace compositor/window server and isolated surfaces/capability transfers.
- [ ] Selected virtio-gpu/physical GPU profile with lifecycle and resource limits.
- [ ] Fonts/shaping/scaling, focus/input methods, keyboard operation, accessibility,
  clipboard and drag/drop with explicit authority.
- [ ] Userspace terminal, files, tasks, settings and launcher; serial administration
  and recovery remain available when graphics fails.
- [ ] Visual, interaction, isolation, memory and latency acceptance for the supported profile.

No product UI moves back into Ring 0. A graphical VM does not require every future
laptop or multicore feature, but it must meet the contracts of the devices it uses.

## Stage 10 — Production candidate and daily-use qualification

**Status: Partial for the console profile, planned otherwise.** The
[console release profile](docs/CONSOLE_RELEASE.md) documents compatibility, recovery
and publication procedures. There are no candidate hashes, no independent
reproduction and no migration qualification. Evaluated per supported
product/profile, including console-only.

The console release checklist below consumes implementation and test evidence; it
does not require an R3 label as an input. Passing C5's workload gates and this
checklist permits the R3 designation. Production promotion is a later, separate
review. This avoids making C5, R3 and Stage 10 prerequisites of one another.

### Independent console release checklist

- [ ] Review the R1, S1/S2 and C1–C4 evidence and C5 workload results against the exact advertised profile; verify all included guarantees and excluded capabilities.
- [ ] Reproduce upgrades, authorized rollback, backup/restore and recovery from prior supported versions, including interrupted activation and failure during recovery. For the first version, retain its tested initial-install/recovery path and freeze the future migration contract.
- [ ] Publish profile limits, ABI/storage compatibility, image hashes/provenance, dependency/trust assumptions, maintenance/support policy and unresolved risks.
- [ ] Have an independent environment reproduce the candidate image and console workflow; retain fault/coverage/resource evidence. Scheduled failures must block promotion or become explicitly tracked work, never disappear from the record.
- [ ] Compare performance only with equivalent named workloads/configurations and reproducible data. No universal-superiority or “perfectly safe” release language.

### Production promotion

- [ ] After R3, satisfy the Hardened preview requirements and the Stage 6/network/hardware gates for every advertised threat model and configuration, then pass the production-candidate review in the quality plan.
- [ ] For physical daily use, attach the selected Stage 8 machine/device/power and recovery results; for a graphical product, attach Stage 9's interface, isolation and accessibility results.

Stage 9 is required only for a graphical product. It is not a hidden prerequisite
for a qualified console-only release.

## Cross-cutting scorecard

Each candidate publishes a claim-to-evidence ledger: source/build/profile identity,
positive and negative tests, failure/recovery outcomes, counters before/after,
coverage limitations and independent reproduction. Missing evidence is marked
missing. Track correctness, authority, recovery, bounded work, performance,
maintainability, hardware behavior and user-visible workflows separately.

## Benchmarking against Linux or another system

Pin both versions and configurations; declare feature differences, hardware/device
models, workload source, warmup/cache policy, sample count, raw measurements,
spread and failures. Compare boot-to-usable-input rather than an earlier internal
marker. Measure the work a user requested. A faster result applies only to that
experiment and must not be obtained by omitting required isolation or durability.

## How roadmap changes are made

Every update names the code baseline, new evidence, affected task IDs, dependencies,
compatibility/rollback consequences and source revisions. Reconcile the limitations,
README, subsystem contracts and quality plan together; preserve historical decisions
as history. A checkbox cannot advance on a code change without its scoped evidence.
Research proposals do not count as implementation. No target is lowered merely to
turn a failing test green, and no release label advances because this document grew.
