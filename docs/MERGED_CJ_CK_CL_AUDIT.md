# CJ / CK / CL merged acceptance audit

Scope: `git diff a9ce0fc23eb183f081acc9d9e16ac0ecc4c67d2b -- ROADMAP.md`.
Initial clean merged HEAD was `0f197012e025592c715a9ff35215729ec62fb0f4`.
Exactly three items changed from unchecked to checked. All three retain real
passing local evidence for each criterion; none needs a Partial downgrade.
This does not close full C5 qualification or any other unchecked criterion.

## Criterion review

| Newly checked item | Exercised implementation and retained evidence | Decision |
| --- | --- | --- |
| N1.5: throughput / latency / CPU / memory / queues before tuning defaults | `tools/perf_console.py` measures eight checked UDP and eight checked TCP exchanges, returned bytes/batch wall latency, QEMU CPU counters, guest frame baselines and static network/DMA footprint. `tools/perf_network.py` validates three same-image fault samples and observed RX/TX queue maxima. `userspace/shell/src/perf.rs` checks exact payloads and failures; device tests exercise queue counters. Three release samples, three fault samples and full regression output are retained under `evidence/c5-performance/`. | Keep checked for the stated bounded local TCG baseline. Host CPU, batch latency, static/frame memory and observed queues are explicit; saturation and physical performance are not claimed. No tuning default was introduced. |
| C5 combined workflow: boot; edit/cancel commands; project creation; edit/save/reopen; native launch; pipe; stuck-work cancellation; shell recovery; reboot; durable bytes | `tools/test_console_workflow.py::WorkflowProof` orders every action in one normal-image campaign. Actual native pipelines and cancellation are followed by shell replacement, QMP-proven guest reset, a newer restored generation and exact NOTE/COPY readback. The independent disk decoder compares both complete files and a second remount preserves the disk hash. Retained `evidence/c5-workflow/full-workflow/` UART and QMP replay through current validators reaches 151/17 steps and generations 1→10 / 10. | Keep checked. Every requested action has actual combined evidence, not just separately named tests. |
| C5: eight application processes plus shell in 512 MiB; actual configurable quotas | One retained `ps` contains eight distinct live native task/PID pairs while the shell responds; QEMU arguments pin 512 MiB and one CPU. `ProcessHandles` enforces per-owner quota 0..8, invalid/shrink/exhaustion refusal, reuse and cleanup. Native authority/zero/full/shrink probes and host quota tests passed. Killing/reaping all eight restores the exact frame baseline. `tools/test_console_workflow_harness.py` rejects aliased/dead/wrong identities and omitted/reordered/forged evidence. | Keep checked. Held real Ring 3 applications establish this workload floor; busy-app and sustained/soak qualification remain open. |

The 92 files indexed by `evidence/c5-performance/index.json` and all 280 workflow
manifests in `evidence/c5-workflow/full-suite-index.json` exist and SHA-256 match.
Index integrity was checked separately from reading the actual assertions and
raw records. The previous complete branch runs retain exit-zero results and
actual output. All local ROADMAP link targets exist.

The roadmap summary's stale four-process / 20-handle limits were corrected to
nine processes / 32 registry entries and the selectable eight-child quota. Its
historical batch counts remain historical. N1.1/N1.2 implementation gaps and C5's
soak, complete IRQ-masked timing and independent reproduction remain open.

## Failure investigation and focused change

The first full run on clean `0f19701` passed host tests, including 669 kernel
tests, then expired at the unchanged 30-second serial-input deadline. An unchanged
targeted replay also expired. Both were progressing through internal service
console commands before `GENOS_READY`, without a fatal marker. The serial
freshness challenge had therefore not yet been issued.

The merged workload combines more process/quota probes with larger sparse TCP
receive state. Commit `f831bd4` removes unnecessary whole-state copies when
extracting passive peer metadata, and checks empty polling slots by reference
before copying only occupied operations. State transitions, scan order, probes,
assertions and all deadlines remain unchanged; unsafe source-context hashes were
reviewed and refreshed. The next full run passed serial input at 29,294 ms.
This supports aggregate boot-cost pressure; without controlled A/B timing it
does not establish copying as the sole cause.

That full run passed all 188 CPU mapping-access cases and normal debug/release
boots, then timed out in interactive recovery at step 121 (`wait 1`, expecting
`job still running`). The previous child launch matched; the transcript has no
subsequent command echo. It cannot distinguish late submission at the global
120-second deadline from stalled/dropped input. There is no expectation mismatch.
An unchanged `cargo xtask test-recovery` subsequently passed interactive recovery
and every failure/transfer case. A temporary host idle-sleep inhibitor was enabled
for continued testing; this is not evidence that sleep caused the failure.
The [retained run index](evidence/merge-cj-ck-cl/index.json) includes the failed
full runs, raw serial/manifests, unchanged passing replays and their hashes.

## Host contention and QMP startup race

A further clean `a930c07` full run again exceeded the 30-second pre-ready gate.
Host `uptime` then reported load averages 25.19 / 83.68 / 105.06. Testing paused
until the one-minute load fell to 9.30. The next unchanged full run passed serial
input at 25,474 ms and passed storage, network and memory gates, but failed the
NX-stack base profile before guest execution: `QMP greeting missing`.

Its retained `qmp.json` contains a real asynchronous `RESUME` event as the first
received frame. The client assumed the first frame must be the greeting. Commit
`aecb649` retains bounded startup events while still requiring an actual QMP
greeting before sending commands. The original 10-second whole-exchange deadline,
64-message/1-MiB caps, matched response IDs, capability negotiation, accelerator
readback and all guest fault assertions remain mandatory.

All 15 backend regressions passed, including the captured event ordering,
missing/malformed greeting refusal without command writes, event floods and
deadline exhaustion even when the greeting is already buffered. The full
protection gate now executes those regressions. An unchanged NX-stack probe
subsequently passed all four CPU profiles on clean `aecb649`. Host load later
spiked again to 68.98, so unrelated workloads remain a material timing variable;
no other process was stopped and no test budget was extended.

## Coordination probe dispatch/timer mismatch

The next full run on clean `d1f9d88` passed serial input in 23,873 ms, all 188
protection cases, normal/recovery boots, recovery failures/transfers and session
recovery. Validation scripting then reported `USER_COORDINATION_FAILED`.
The retained syntax-case UART shows two early timer preemptions, the child's
initial connect refusal and ten-tick retry sleep, then successful child exit 7,
parent message receipt, endpoint close and exact parent output. Its final exit
had not been dispatched when the probe's 24 one-dispatch iterations ended.

Commit `70bffb4` separates bounded dispatcher work from synthetic elapsed time,
using the neighboring fan-in probe's existing eight-polls-per-tick policy and
stopping each inner loop on idle. The 24-tick horizon, all original observations,
both exact exit statuses, wait/reap/active/reclaimed checks and host deadlines
remain mandatory. Each round now also restores its exact physical-frame count.
No production scheduler behavior changes.

A second native round delays the parent until tick 10, forcing real denied
connect and ten-tick retry sleep. The probe requires that retry observation;
it does not inject or claim deterministic hardware preemption. Clean `70bffb4`
passed all ten targeted scripting cases, including five separate validation
boots with `USER_COORDINATION_RETRY_OK ticks=24 polls_per_tick=8 reclaimed=true`.
The original failure and all targeted raw logs/manifests are retained in the
same run index. This corrects the harness's dispatch/time model and adds an
adversarial case; it does not omit a scenario or relax a success assertion.

## Latest full-suite result: failed; acceptance remains unverified

The complete `cargo xtask test` on clean `c60fa04` exited **1**. Host tests passed,
but `serial-persistence-create` exceeded its unchanged 60,000-ms pre-ready
deadline. Its UART contains successful coordination/retry markers and continued
process launch/kill/reap stress through PID 72; no guest failure marker or
freshness challenge occurred before timeout. Host load averages were
23.78 / 18.93 / 17.65. The full output and raw failed run are retained and hashed
in the same index. This is **not** a green merged-source acceptance result.

The focused QMP and coordination fixes have passing targeted evidence, and every
newly checked roadmap item has retained criterion evidence as audited above.
Finishing the requested acceptance still requires one uninterrupted complete
run on a host able to meet the original deadlines. No unrelated workload was
stopped, no wall deadline or success assertion was relaxed, and no test was
skipped. Further full retries were stopped under continuing external host
contention rather than claiming separate partial runs compose a full pass.
