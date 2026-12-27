# F7.2 public-guarantee and failure review

**Partial, local implementation.** The starting source `c5d821b` had no F7.2
checklist or Partial note. This document establishes the checklist rather than
inferring completion from the existing subsystem checkboxes. The scope is the
current experimental single-BSP contract on the named reference VM, including
the later implemented console interfaces. Planned packages, physical hardware,
SMP, arbitrary Internet peers and stable-version support are not public promises.

## Criteria checklist

- [x] Inventory the current public contract families and distinguish unsupported
  operations from missing evidence. The 32-family table below rolls up the
  [compatibility boundaries](COMPATIBILITY.md) and current component contracts.
- [x] For every family record success, negative, exhaustion, cancellation and
  cleanup separately. The [checked map](F72_GUARANTEES.json) names production
  source, exact executed tests, assertions and retained clean-source results.
  Synchronous operations without a cancel interface have a written N/A reason;
  N/A cannot waive success or masquerade as a cancellation test.
- [x] Review actual failing cases separately from intentionally injected negative
  tests. The table below preserves outcomes and unresolved causes.
- [x] Repair the newly found production initrd admission gap and retain a real
  old-source counterexample plus negative/exhaustion/abandoned-iteration tests.
- [x] Review actual caller/alias/IF/assembly/retirement obligations for critical
  entry, process, copy, page-table and DMA paths and the four explicit unsafe
  impls present on the historical F7.2 source, in the
  [bounded source review](F72_UNSAFE_REVIEW.md).
- [x] The merged branch supplies the separate
  [F4.4 every-site semantic review](F4_UNSAFE_REVIEW.md), including additional
  unsafe implementer contracts. Its recorded full execution remains tied to its
  original source; changed parser/caller identities require integration review.
- [x] Retain fresh exact-old-source system reproductions of the cycle-232
  overflow and backward clock, with fixtures, source/profile identities,
  serial/QMP and outcomes in the [capsule](evidence/f7.2/README.md).
  The original historical records are still absent; these are new reproductions.
- [x] Check retained old-source counterexample source, failing outcome, fixtures and
  observations independently from successful host proofs. Reject missing cases,
  relabeled success, changed artifacts and reference-budget exhaustion.
- [x] Expand the historical discovery audit below and expose protection and
  boot-policy families explicitly; four bounded boot host modes now have proofs,
  while remaining hardware/restoration boundaries are marked open.
- [ ] Finish an exhaustive historical counterexample/guarantee-boundary audit before
  claiming every public guarantee has all required retained boundary evidence.
  The host-layer map and linked system checklists are a review aid, not proof
  that the inventory of promises or failures is exhaustive.

These remaining tasks are engineering/evidence work. No Linux/KVM, physical
hardware, independent human or wall-clock dependency is asserted for F7.2.
Separate execution/qualification gates retain their own status.

## Guarantee/evidence map

Every row has all five mode cells in the JSON map. Each evidence cell states the
assertion, not just a test count. Test references resolve to the exact successful
`test NAME ... ok` line in a SHA-256-pinned retained log and to the byte-identical
source file at that run's Git revision. The October 27 continuation bound all 145
references to clean `b260424` in the [fresh host log](evidence/f72-continuation/host-tests.txt)
and [result](evidence/f72-continuation/host-result.json), with 319 workspace inputs
checked against that revision. The [October 27 integration refresh](evidence/f72-integration-2026-10-27/README.md)
now binds all 145 references and 321 production inputs to clean `00684c9`, including
the target branch's newer implementation and test changes. The current map binds
146 references to clean `58b604d6` in the
[December 27 host run](evidence/december-27-reference-boots/result.json). The historical runs
remain retained, without being relabeled as current execution. The earlier multi-run map checked the test module
but could miss changes in production dependencies such as storage/network
implementation files; it did not establish current execution of those dependencies. The historical 143-reference map used clean
`beda05f` and its [result record](evidence/f7.2/result.json) and
[full output](evidence/f7.2/full-suite.txt): 631 kernel tests, all 188 CPU mapping
cases and the final console workflow passed in 2,471.137 seconds. Raw system
records remain in [this item's capsule](evidence/f7.2/README.md). That historical
evidence-only follow-up changed no runtime or test implementation. The October 21 merge combined
F7.2 whole-archive validation with F4.4 borrowed-slice admission; historical
evidence is not relabeled as execution on the current commit.
The [merge host record](evidence/f72-merge-2026-10-21/result.json) and
[output](evidence/f72-merge-2026-10-21/host-tests.txt) refreshed the 11 references
whose source changed in that merge: firmware pages, DMA buffers and RamFs.
They ran on clean merge `02da0b3` (634 kernel and 22 bootloader library tests).
The remaining 132 references then retained their byte-identical historical sources.
The obsolete raw-constructor proof is replaced by the borrowed-input malformed
archive test; boot range admission remains separately mapped under handoff.
This refresh does not claim a new complete VM or `cargo xtask test` run.

The initial collector omitted the full run's two final-console byte streams;
the capsule records that gap and retains a separate successful console rerun
with losslessly encoded raw bytes and all manifest-listed hashes verified.

| Map family | Public contract and boundary evidence |
| --- | --- |
| `firmware` | [Kernel loader](KERNEL_ELF.md): stale ExitBootServices retry, allocation rollback and exact exhaustion; no runtime cancellation interface. |
| `handoff` | [Boot handoff](F11_BOOT_HANDOFF.md): version/range/provenance/capacity refusal, immutable input, actual malformed-handoff VM cases. |
| `kernel-elf` | [Kernel ELF](KERNEL_ELF.md): whole-plan admission, every truncation, bounded copy/BSS, allocation rollback and real loader rejection fixtures. |
| `initrd` | [GRD1 compatibility](COMPATIBILITY.md): complete immutable archive admission, invalid later record, impossible counts, exact borrowed bytes and independent iteration. |
| `cpu` | [CPU features](CPU_FEATURES.md) and [return qualification](F14_RETURN_QUALIFICATION.md): single claim, saved-state/return policy, pointer retirement; strict IRET failures stay failed. |
| `irq` | [IRQ guards](IRQ_GUARDS.md): rank/capacity/nesting refusal, delayed cancellation, unwind cleanup and tracked real IRQ probes. |
| `frames` | [Memory](MEMORY.md), [device pins and sharing](FRAME_GRANTS.md): exact accounting, stale denial, physical/metadata exhaustion and retirement. |
| `user-copy` | [Copy contract](MEMORY.md#user-copy-and-physical-permission-checks): complete-range validation before transfer, failed copy/cancel, owner cleanup and real Ring 3 boundaries. |
| `heap` | [Owned heap](USER_HEAP.md): bounded map/unmap admission, foreign denial, fragmentation, every construction cutoff and exact rollback. |
| `handles-ipc` | [Userspace](USERSPACE.md): local typed registries, exact generation/rights/owner, queue/capacity limits, waiter retirement and stale reuse. |
| `spawn` | [Native spawn](NATIVE_SPAWN.md): exact startup/grants, invalid ELF/ABI/authority, every private cutoff, unpublished cancellation and panic cleanup. |
| `stored-programs` | [Stored executables](STORED_PROGRAMS.md): whole-container admission, bounded metadata/generation, no partial publication; execution cancellation belongs to lifecycle. |
| `streams` | [Streams checklist](STREAMS.md#acceptance-checklist-and-retained-evidence): exact partial bytes, authority, exhaustion, cancel/timeout, close/exit/fault/kill and copy failures. |
| `supervision` | [Service checklist](SERVICE_SUPERVISION.md#acceptance-checklist): discovery/restart limits, reserved console, partial-group rollback, cancel/stop and unrelated-peer preservation. |
| `vfs` | [Transactions](VFS_TRANSACTIONS.md): atomic namespace effects, byte/node quota, refusal, chunk cancellation and staging reclamation. |
| `file-tools` | [File tools](FILE_TOOLS.md): real copy/move/edit/cwd paths, denied traversal, chunk cancel, malformed partial I/O and exact staging cleanup. |
| `storage` | [Storage](STORAGE.md) and [fault schedules](FAULT_SCHEDULES.md): acknowledged versus recovered state, unknown outcome/quarantine, full volume, repeated recovery failure and dirty-cache retirement. Admitted synchronous commit has no cancellation point. |
| `offline-storage` | [Storage transfer/manifests](STORAGE.md): exact snapshot bytes, aliases/races, name/format budgets, process interruption, no-replace publication and own-temp cleanup. |
| `diagnostics` | [Memory status](MEMORY.md#terminal-diagnostics): immutable per-open snapshots, malformed/oversized/exhausted refusal, stale owner/close cleanup; no pending snapshot cancellation operation. |
| `network` | [TCP subset](TCP_REQUIREMENTS.md) and [schedules](FAULT_SCHEDULES.md): bounded bytes/backpressure, malformed slots/packets, retry exhaustion, old-reply rejection, owner cancellation and real network variants. |
| `dma` | [VirtIO profile](VIRTIO_PROFILE.md): dynamic TX reset retirement versus permanent queue quarantine. The missing combined dynamic-TX interrupt/reset delivery proof remains F5.4 work. |
| `terminal` | [Modes/jobs](JOBS.md): exclusive owner, stale/foreign denial, bounded editor, input latch cancellation, exact restoration and tracked real byte/mode fixtures. |
| `pipelines` | [Pipelines](PIPELINES.md): bounded native stages, all construction cutoffs, parked/running cancellation, exact bytes and real exit/fault/kill cleanup. |
| `scripts` | [Scripting](SCRIPTING.md): parse before effects, exact grammar/work budgets, close-before-execute and repeat reclamation. Whole-script cancellation is not implemented or promised. |
| `power` | [Guest power checklist](GUEST_POWER.md): exact console authority, issue/restart ceilings, stop/cancel/drain, QMP shutdown/reset and persistent readback. |
| `sdk-evidence` | [SDK](SDK.md), [reference](REFERENCE_VM.md) and [verification](VERIFICATION.md): no-replace export, exact live source/profile evidence, missing/duplicate/embedded/stale refusal and abandoned-run retention. |
| `entropy` | [Security](SECURITY.md): bounded CPU seed retries, generator output, stuck/repeated seed refusal, reseed/request exhaustion and scratch/state retirement. No snapshot-unique nonce promise. |
| `framebuffer` | [Framebuffer ownership](FRAMEBUFFER_OWNERSHIP.md): admitted extent, padding/canaries, extreme geometry, separate owned surfaces and scoped restoration. |
| `clock` | [Logical ticks](TICK_CLOCK.md): fallback/hardware transition never reverses/double counts, saturation and retirement of fallback; no calibrated elapsed-time promise. |
| `protection` | [Memory](MEMORY.md) and [CPU protections](CPU_FEATURES.md): explicit hardware permission, physical-alias and stale-translation boundary mapping remains open in all five modes. Existing component evidence is not silently waived. |
| `boot-policy` | [Engineering quality](ENGINEERING_QUALITY.md): host complete-transcript admission, forbidden-marker rejection, repetition budgets and abandoned-run retention now have exact proofs. Production-image restoration and actual normal/validation VM boundary audit remain open. |
| `paths` | [Path/cwd authority](USERSPACE.md): canonical relative navigation, owned root, every directory, output-length refusal and no partial creation. |

This map's machine-checked proofs are the **host layer**. They do not alone prove
CPU faults, volatile MMIO, DMA, firmware or persistent-device behavior. Those
boundaries use the linked component checklists and retained VM capsules. Pending
strict-return, combined DMA-delivery, full-span latency, long-run and independent
qualification requirements must not be inferred from a host test result.

## Actual failures reviewed

| Actual observation | Review and permanent evidence |
| --- | --- |
| Malformed second initrd record exposed a valid first record on original `c5d821b`. | [Exact original source/fixture result](evidence/f7.2/baseline-result.json), [fixture](evidence/f7.2/baseline-fixture.rs) and [failed output](evidence/f7.2/baseline-ramfs.txt) reproduce `left: 1` versus required zero published files. The production parser now validates the complete declared archive before publication. The merged constructor accepts a borrowed slice; the sole raw conversion stays at the validated boot handoff with retained-allocation lifetime/alias obligations. Historical F7.2 instead used an unsafe raw constructor. |
| Pressure warmup omitted `/USER`; lifecycle fixture used a stale stream API. | [Retained F6.6 review and raw failures](evidence/f6.6/README.md) distinguish fixture bugs from production corruption. Both were fixed before acceptance; failures remain retained. |
| Serial/no-HTTP/observation/full-pipeline deadlines and occupied TCP port. | [F6.4 actual attempt review](FAULT_SCHEDULES.md#retained-result-and-reconstruction) and [F6.6 attempts](evidence/f6.6/README.md) retain failed outputs and later unchanged-budget passes. Contention is not established as the cause of every timeout. No budget or validator is waived. |
| Network validation missed its 120,000 ms challenge deadline. | [Retained failed and later passing network records](evidence/merge-2026-10-20/index.json) preserve source/image/command identity. No cause is established by this review. A later pass does not make the failed run pass. |
| Diagnostic byte counter panicked at lifecycle cycle 232. | [Original failure description](LIFECYCLE_QUALIFICATION.md#diagnostic-overflow-found-by-this-workload), production `diagnostic_counter::tests::{byte_boundary_does_not_panic_wrap_or_repeat_a_boot_milestone,totals_saturate_even_for_an_overflowing_increment}` and retained later 10,000-cycle execution. The [fresh old-source reproduction](evidence/f7.2/system/f72-historical-lifecycle/1792548795989794000/manifest.json) retains all 231 completed cycles, cycle 232's original panic at `userspace.rs:6503`, fixture and live QMP. The first one-off observation check incorrectly expected panic-message text; its failed attempt is retained separately. |
| First hardware tick selected a smaller clock after fallback progress. | [Historical verification](VERIFICATION.md#october-13-monotonic-clock-and-immutable-coverage-campaigns), production `tick_clock::tests::{first_hardware_tick_preserves_every_fallback_boundary,polling_and_hardware_interleavings_never_reverse_or_double_count}` and fresh full-suite output. The [fresh pre-fix source run](evidence/f7.2/system/tick-clock-evidence/1792548704839359000/manifest.json) retains `before=3 first=1 final=3 monotonic=0`, with live QMP; its ordinary validator correctly fails. A separately retained fixed historical source passes `before=3 first=4 final=6`. |
| Malformed zero socket slot and RX coalescing/completion ownership regressions. | Permanent binary input `tools/parser-stress/corpus/socket-zero-slot.bin`, `socket::tests::malformed_slot_bytes_are_rejected_without_mutating_live_sockets` and real production device completion tests. These are retained regression inputs, not reconstructed original crash transcripts. |

Expected injected failures (OOM cutoffs, bad copies, failed flush/reset, malformed
CPU return fixtures) are negative evidence, not newly discovered production
crashes. Their seed/operation bounds and actual execution outcomes stay in the
component evidence; in particular strict IRET and unknown reset never acquire a
success label from a different backend or later completion.

The historical F7.2 run covered seven parser regressions, including a raw-constructor
fixture. The merge retains six safe F7.2 parser tests plus two F4.4 borrowed-input
tests, for eight current tests. The obsolete raw-call fixture is removed with its
API; numeric/range admission remains the boot-handoff responsibility.

## October 27 continuation: finite discovery audit

The discovery pass reviewed this checklist/map, the failure-bearing passages and
section inventory in `VERIFICATION.md`, and the linked TX/RX, permanent-DMA,
interrupt-admission, stack, framebuffer, recovery and TCP contracts. It found the
following omissions from the original eight-row summary. This is a finite
source/document review, not an assertion that every historical Git revision or
public promise has been enumerated.

| Missing observation | Review and evidence classification |
| --- | --- |
| Endpoint zero-slot subtraction | [Historical verification](VERIFICATION.md#foundation-continuation--2026-09-08); `endpoint::tests::exact_handle_owner_tag_generation_and_registry_are_required` checks all low-byte slots. The socket corpus does not replace this endpoint boundary. Original raw failure is not in the retained capsule. |
| Four-CPU firmware-stack probe overflow | [Owned-stack ADR](adr/0005-owned-kernel-boot-stack.md); current BSP four-vCPU boot is a system regression, not the original pre-Rust fault transcript. Original raw failure remains unavailable in tracked evidence. |
| Release LTO/code-model link incompatibility | [Historical verification](VERIFICATION.md#foundation-continuation--2026-09-08); release disables LTO in `Cargo.toml`. Current release linking is regression evidence, not a retained original failed linker invocation. |
| Recovery consumer rejected a complete 75-byte quarantine report | [Historical verification](VERIFICATION.md#october-10-scoped-current-process-access-and-storage-quarantine); shell `storage_status` tests accept both complete outcomes and reject incomplete/inconsistent records. Original remote raw failure is described under historical `build/`, absent from the retained capsule. ATA timeout cause remains unestablished. |
| Framebuffer clipping changed Bresenham phase | [Historical verification](VERIFICATION.md); `clipped_line_phase_matches_original_raster_for_all_small_endpoints` retains the bounded oracle including (-2,-2) to (0,2), pixel (0,1). Original raw failed oracle is absent. A [fresh exact-old-source replay](evidence/f72-continuation/framebuffer/result.json) now retains failure on `c121a59` and passes on fixed `33810c0` and current `709fe09`, with the same appended fixture, exact archived dependencies and padding/tail assertions. Host RAM only; no original-run or MMIO qualification claim. |
| TX timeout allowed exposed DMA overwrite | [TX ownership](TX_QUEUE_OWNERSHIP.md); current timeout/late-completion and production device tests deny reuse. Old `719757d` counterexample is described but its raw `build/tx-timeout-counterexample/` files are absent from tracked evidence. |
| RX duplicate prefix republished a buffer before full admission | [RX ownership](RX_QUEUE_OWNERSHIP.md); duplicate-position and device tests quarantine before first take. Old `6d149ad` counterexample is described; original raw files are absent from tracked evidence. |
| Repeated failed/absent device discovery could revisit DMA | [Permanent DMA](PERMANENT_DMA.md); production repeated-initialization/unavailable-device tests deny DMA access and reclaim. Old `d203b43` counterexample is described; original raw files are absent from tracked evidence. |
| Repeated interrupt initialization rewrote live controllers/tables | [Interrupt admission](INTERRUPT_ADMISSION.md); phase tests and the real repeated-init harness cover denial. Old `9884f31` repeat-before-seal failure is described; original raw files are absent from tracked evidence. |
| Clone rollback could retain a parent edge to a released table | [Historical verification](VERIFICATION.md); every-cutoff parent-edge assertions are retained regressions. Removing unlink is a mutation control, not an exact old-source crash. Original `build/f3-close-evidence/` control is absent from the tracked capsule. |
| TCP retry retransmitted a younger publication too early | [TCP review](TCP_REQUIREMENTS.md) and retained [timer control](evidence/n1-flight-followup/timer-negative-control.txt) / [passing targeted run](evidence/n1-flight-followup/timer-targeted.txt). The failed control reinstates old behavior; it is not an exact original-source replay. |
| TCP persist reopening at the silence deadline expired queued tail | [TCP review](TCP_REQUIREMENTS.md) and retained [reopen control](evidence/n1-flight-followup/reopen-negative-control.txt) / [passing targeted run](evidence/n1-flight-followup/reopen-targeted.txt). The failed old-guard mutation stays a negative control. |

The explicit remaining work is to audit all five modes of protection and the
remaining boot-policy production-image restoration/actual VM boundary against
exact retained system assertions; finish the historical inventory
beyond this finite document pass; recover or reproduce missing original failures
where necessary, preserving the distinction from regression-only evidence; and
review guarantee assertions against their actual boundary/caller dependencies.
No Linux/KVM or physical-machine blocker prevents this review work. The fresh
full regression attempt on clean `709fe09` was [blocked at the machine-wide lock](evidence/f72-continuation/full-blocked.json)
for at least 165.2 minutes and was interrupted before `cargo xtask test` started.
Its [raw output](evidence/f72-continuation/full-blocked.txt) is not a failed test
or a full-suite pass. Other worktree runners were not changed; their underlying
lack of progress was not diagnosed. A fresh locked full run remains required.

The checker now refuses a negative N/A, since every advertised guarantee requires
a negative test. It also binds every successful proof to one committed host run
and a conservative workspace source set: all tracked files under the shipped
crates/xtask and parser corpus, the included reference configuration, license and
SDK documentation, and root manifests, lockfile and toolchain/target settings.
Changing a production dependency while leaving its test file unchanged therefore
invalidates the map. This records source identity, not dependency correctness or
an exhaustive build-environment attestation. The test-name regex is a lexical
sanity check; it does not parse Rust modules or prove the assertion's meaning.

## Check, execution and rollback

```sh
python3 -m unittest discover -s tools -p test_guarantees.py
python3 tools/check_guarantees.py
python3 tools/check_guarantees.py --require-complete
cargo test -p kernel --lib ramfs
```

The ordinary check validates a partial map and prints its open criteria. The
strict command **must fail while F7.2 is Partial**. Missing modes/families/files, production dependency drift, missing/changed
counterexample fixtures or observations, relabeled successful counterexamples,
nonretained paths, symlinks, source drift, wrong/dirty/failed revision records,
changed logs, absent/duplicate/embedded success lines and reference/file budgets
fail both modes. The gate is read-only; refusal cannot erase another run or
rewrite a baseline. Counterexample checks require the specific prefix-publication,
backward-tick or ordered cycle-232 panic signature; a generic compile error or
timeout cannot substitute for a reproduced defect. Manifest-listed fixture,
serial and QMP inventories must match the checked artifact index. `cargo xtask test` runs its negative tests and the consistency
check before the existing acceptance suite. Adding a family changes the explicit
reviewed family set, rather than silently reducing coverage.

This is an engineering consistency check, not authenticated attestation or an
automatic proof that a test name establishes the stated guarantee. Assertions,
N/A reasons, source/caller review and exhaustive inventory still need review.
Historical Git blobs are captured before their size is checked: the gate bounds
accepted file sizes, not Git's temporary stdout allocation. It is a reviewed
local-repository tool, without a process-memory limit for arbitrary repositories.
No changed unsafe inventory is automatically accepted. The parser change rejects
malformed archives earlier; valid GRD1 and tolerated trailing bytes retain their
format. Matched boot bundle rollback needs no persistent-data migration. Revert
the parser, gate and wiring together if rolling back; retained failed evidence
continues to describe its original source.
