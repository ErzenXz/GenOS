# DA/DB/DC/DD/DE merged criterion audit — October 27

Compared `ROADMAP.md` against pre-batch
`79916aa5422193544fbc834fa4aff4cac2c85bcc`. The merged source was clean
`193325718e51af075669a9361fb896083f39baa8`. Only F4.1 and F4.2 changed from
unchecked to checked. Storage S2.2/S2.3, TCP N1.1/N1.2 and security SEC1
remain Partial: their bounded additions do not satisfy their remaining criteria.

## Skeptical checkbox review

Both checkboxes retain real local evidence at their stated scope. Neither needs
reverting to Partial. Historical qualification belongs to its recorded source;
the combined-source full regression is a separate result below.

| Item and every named criterion | Implementation and retained execution checked | Decision |
| --- | --- | --- |
| F4.1: process state, CPU context, scheduler, ELF loading, user-copy, lifecycle and syscalls | The [criterion map](F4_CLOSE_OUT.md#f41-criteria) matches the wired `userspace_state`, `cpu_context`/`context_slot`/`cpu_local`, `scheduler`, `native_image`/`userspace_image`, `userspace_copy`, `userspace_lifecycle` and `userspace_syscall` modules. Host tests exercise admission, exhaustion, failure and cleanup. Retained VM serial logs include `PROCESS_OWNER_READY`, `USER_COPY_READY`, full-table/launch/copy-out/cancellation rollback, stale requests and exact reclamation. | Keep checked |
| F4.1: remaining typed handles and clear failure/cleanup interfaces | All ten ABI handle kinds are accounted for: process, file, endpoint send/receive, socket, stream read/write, executable, console and lifecycle. The same map identifies owning modules, publish-last admission, revoke-before-drop cleanup and capacity/stale/wrong-owner/cancellation tests. `PrivateProcess` guards unpublished children; managed cleanup revokes authority and pending work before reclaiming frames. | Keep checked |
| F4.2: classify every mutable ownership root | The [caller review](F4_CALLER_REVIEW.md) and [checked records](kernel-ownership.json) cover boot-only, coordinator-owned, IRQ-shared and emergency-safe roots, including growth-provider, AP-parking and isolated VM roots. The current checker matches all 89 initialized lexical static occurrences. This is supported by semantic caller review, not treated as an automatic aliasing proof. | Keep checked |
| F4.2: scoped access without escaping mutable borrows | `ScopedCell` and `ContextSlot` use higher-ranked callback access. [Retained compile-fail proof](evidence/f4-qualified/compile-fail.txt) rejects borrow escape; runtime tests exercise exclusion, reentry, unwind and reuse. Permanent hardware claims retain drop/unwind/competition/layout tests; real VM table/stack claim refusals, four assembly-pointer retirement refusals and nested-fault containment remain linked by the [criterion map](F4_CLOSE_OUT.md#f42-criteria). Raw hardware aliases have explicit lifetime/publication contracts; broader DMA/SMP support is not claimed. | Keep checked |

`python3 -B docs/evidence/f4-qualified/replay.py` passes: 1,574 hashed artifacts,
including the clean locked full gate on `a112f66`, 742 kernel tests, 19
compile-fail checks, targeted root-admission commands and actual VM serial proof.
The [capsule](evidence/f4-qualified/index.json) retains its source identity and
interrupted attempts. Review also checked actual module wiring and cleanup paths,
rather than accepting marker names alone.

`python3 tools/console_progress.py` reports 76/100 (50/60 foundations, 6/8
storage, 18/19 applications/terminal, 2/13 qualification). Roadmap prose now
distinguishes the historical 74/100 count and earlier F4 slices from this batch.

## Combined-source execution

[Retained attempt logs, VM artifacts and hashes](evidence/da-de-merged/attempts.json)
include both failed runs and the before/after harness regressions.

The first invocation could not write the sandbox-protected shared Cargo cache;
no tests ran. Subsequent locked invocations use a temporary writable Cargo cache,
`CARGO_BUILD_JOBS=2` and `RUST_TEST_THREADS=2` with unchanged test criteria.

On clean `1933257`, all 759 kernel tests, 16 growth-provider tests, 63 shell
tests, 137 xtask tests and eight importer tests passed. The first VM invocation
missed its original 60-second deadline (ready at 47.7 seconds; challenge response
too late). `uptime` was 10.95 / 15.91 / 15.46. An unchanged-source full retry
passed that stage, storage recovery, both network variants, SDK and every
process-construction allocation cutoff.

That retry later failed the IDT-NX `both` profile before guest evidence because
QMP connect returned `ConnectionRefusedError`. QEMU can publish its Unix socket
path after bind and before listen; the harness incorrectly treated pathname
existence as connection readiness. Commit `721fd5f` retries only refused/missing
startup connections within the existing deadline. Wrong accelerators, malformed
responses, guest exits and later QMP failures still fail. New deterministic
regressions reproduced the failure before the fix; all 20 exception-harness and
15 CPU-backend tests pass afterward. No kernel code, budgets, assertions or
profiles were weakened.

On clean `3786438`, the next full run passed all host gates, storage/network,
SDK/allocation, all 188 protection cases, normal/release/recovery boots, session
recovery and scripting. Validation pipelines then exhausted the unchanged
90-second cumulative boot/122-step deadline at step 101, while actively receiving
the next fence. `uptime` was 12.65 / 11.83 / 11.03. The single unchanged locked
`cargo xtask test-pipelines` retry passed both modes. No test or runtime change
was made for this transient deadline miss. Both logs and actual VM artifacts
are retained in the attempt index above.

The next complete locked run **passed with exit code 0** on clean
`74241df76bbb970b099acbabac08d43a9d7ac4ae`, with the tree clean before and
after. The [result/source identity](evidence/da-de-merged/final/result.json),
[complete output](evidence/da-de-merged/final/full-test.txt) and
[hashed retained artifacts](evidence/da-de-merged/final/index.json) include ten
current-source validation boots and all 188 CPU/profile manifests and serial
logs. All 759 kernel tests, 16 growth-provider tests, 63 shell tests, 137 xtask
tests and eight importer tests passed. Storage/network/SDK, every allocation
cutoff, normal/release/recovery, session recovery, both scripting/pipeline modes,
console modes, power cases, console workflow and the final HVM matrix passed
in that single uninterrupted invocation.

Only this evidence/status documentation is added after that tested commit. No
executable source or test criteria changed afterward. F4.1/F4.2 remain checked;
no newly checked item was reverted. The roadmap count remains 76/100.
