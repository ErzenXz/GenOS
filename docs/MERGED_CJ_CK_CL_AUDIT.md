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
Earlier failures will remain retained with the eventual complete run result.
