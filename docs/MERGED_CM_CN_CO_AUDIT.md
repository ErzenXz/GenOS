# CM / CN / CO merged acceptance and two-base roadmap audit

Audited clean merged source: `50226cd` on `roadmap/codex-2026-10-14`.
Both `git diff 956acde -- ROADMAP.md` and
`git diff 9c0bdae -- ROADMAP.md` were inspected. The first adds two checked
criteria (N1.3/N1.4); the second adds nine, including those same two.
No newly checked criterion lacks retained local evidence within its stated
scope, so none is reopened. N2 and SEC1/SEC2 remain Partial and unchecked.

## Previous failure confirmed

The [CJ/CK/CL index](evidence/merge-cj-ck-cl/index.json) identifies clean
`c60fa04`, exit 1, host load 23.78 / 18.93 / 17.65 and a 60,000-ms
`serial-persistence-create` pre-ready deadline. The retained full output,
failed manifest, UART and QEMU log all match their indexed SHA-256 digests.
The manifest says `challenge_issued=false, response=false`; UART continues
launch/kill/reap stress with no guest failure marker. This confirms the recorded
failure, but does not prove contention was its sole cause or that later gates
would have passed. The run stopped at that gate.

## Criterion audit

| Newly checked criterion | Actual implementation and retained proof inspected | Decision and limits |
| --- | --- | --- |
| F3.1: exact grant identity; explicit sharing; pinned device buffers; no address-only release | [Acceptance map](FRAME_GRANTS.md#f31f32-acceptance-checklist-and-retained-evidence), 69 SHA-verified [device artifacts](evidence/f3-device/result.json), host/Miri denial/exhaustion/cleanup and native memory/reset UART. `network_device::stop_with` observes reset, clears the descriptor and retires the exact pinned allocation; reset refusal retains it. | Keep checked. Read-only NX sharing and the actual coherent VirtIO TX consumer are proved; general device quiescence/isolation remains F3.2. |
| F4.4: caller obligations, aliasing, synchronization, assembly clobbers, failure containment and unsafe Send/Sync | [Semantic records](F4_UNSAFE_REVIEW.md), current checker covering all 626 sites and 236 source files, plus all 84 SHA-verified [historical execution artifacts](evidence/f4-unsafe/index.json). Reviewed trait contracts, raw boot handoff, failed-pin cleanup, table/entry boundaries and negative/cleanup tests. | Keep checked for the stated agent-assisted source review. Corrected stale current counts; historical 621-site full execution remains identified as historical. No independent-human or whole-kernel proof is inferred. |
| F5.3: per-CPU-ready process/address-space/scheduler/interrupt interface; one admitted CPU | [Criterion map](CPU_LOCAL.md), actual scoped BSP state interfaces and the independent retained verifier, passing all 35 cases including context cycles and four-vCPU single-BSP admission. | Keep checked. F5.4's missing combined dynamic-TX delivery/reset proof remains separate and unchecked. |
| F6.2: every named parser and syscall/handle sequence family; retained counterexamples/invariants/replay | [Target checklist](../tools/coverage-fuzz/README.md#f62-acceptance-checklist-and-evidence-map), independent compact campaign audit of all 19 targets, source hashes, logs, statistics and committed corpus, plus retained regression-prefix records. | Keep checked. Finite coverage-guided host campaigns are not exhaustive verification or hardware qualification. |
| N1.3: distinct process-owner fairness and bounded memory/work/retry/lifetime | [Fairness criteria](TCP_OWNER_FAIRNESS.md), exact-owner shared credits/rotating admission and service in production, passing named host regressions and clean native `c8bc2d3` independent-owner UART/wire overlap with fragmented request witnesses. | Keep checked for bounded TCG traffic. Upstream packet delivery under saturation and general concurrent active streams are excluded explicitly. |
| N1.4: loss/delay/corruption/duplicates/slow readers/peer death/exhaustion; captures and seeds | The same [criterion map](TCP_OWNER_FAIRNESS.md), all 70 SHA/length-verified [capture payloads](evidence/n13-n14/closeout/host-captures.json), six fixed and 64 generated seeds, 6,400 rounds and exact reclamation assertions. Native NIC witnesses and historical full exit-zero records exist. | Keep checked. Synthetic time and bounded campaigns do not establish hardware latency or multi-day soak. |
| N1.5: throughput/latency/CPU/memory/queue baseline before tuning defaults | [Measurement definitions and criteria](PERFORMANCE.md), all 92 SHA-verified indexed artifacts, three release and three same-image/fresh-disk network samples, raw commands/UART, checked bytes, CPU/frame/static memory and observed queue values. | Keep checked. Small exchanges, batch latency, aggregate host CPU and observed maxima are stated precisely; bulk saturation/hardware results are not claimed. |
| C5 combined workflow: every named action through guest reboot and durable readback | [Criterion map](CONSOLE_WORKFLOW.md#acceptance-checklist-and-evidence-map), retained raw write/remount UART replay through current `WorkflowProof`: 151/17 steps, generations 1→10 / 10. QMP proves guest-origin reboot; independent complete NOTE/COPY decoding agrees. | Keep checked. Real combined editing/cancel/project/native launch/pipeline/stuck-job/shell recovery/reboot actions are present; separate tests are not substituted for the combined workflow. |
| C5 eight applications plus shell in 512 MiB; actual configurable quotas | Same retained workflow and quota-validation records: eight distinct simultaneously live native task/PID pairs in one `ps`, responsive shell, exact kill/reap frame restoration; QEMU specifies 512 MiB/one CPU. Current 14 quota constants match documentation; production handles enforce selectable per-owner 0..8 admission with denial/reuse tests. All 379 workflow SHA entries match. | Keep checked. Held applications establish concurrency, not busy-app pressure or soak. |

The frozen original console checklist is **74/100** (48/60 foundations,
6/8 storage, 18/19 applications/terminal, 2/13 qualification). Stage 6 network
criteria are outside that denominator. Earlier 70/100 and other batch counts
are historical. Full C5, N1.1/N1.2, general IPv6 and hardened security claims
remain open.

## Current merged-source runs

All attempts use `~/.genos-codex/fulltest`, which takes the machine-wide
exclusive lock. No tests, assertions, failure cases or deadlines were removed
or relaxed. The source remained clean throughout these attempts.

1. Full suite on `50226cd`: 700 kernel tests and other host gates passed;
   persistence creation/remount passed. `serial-input` expired before readiness
   at its unchanged 30,000-ms deadline while launch/kill/reap stress continued.
   Host load at inspection was 11.54 / 10.78 / 9.72.
2. One unchanged full rerun passed serial input in 27,392 ms and all intervening
   storage boots. Network reached guest readiness in 41,251 ms but expired at
   120,000 ms without mandatory HTTP/TCP markers. Host load at inspection was
   24.24 / 13.67 / 11.05. PCAP shows both HTTP attempts receiving immediate
   RST/ACK to SYN; neither sends HTTP bytes. No packet evidence implicates
   owner receive credits. The host fixture's exact exit reason was not logged,
   so its cause remains unproven.
3. One unchanged locked `cargo xtask test-network` replay failed with
   `sending on a closed channel`: the inbound helper's existing 45-second
   pre-listener wait had expired before listener publication. Host load during
   inspection reached 26.67 / 17.71 / 13.00. This does not establish a passing
   network replay or a kernel regression.

The [retained run index](evidence/merged-cm-cn-co/index.json) preserves outputs,
failed manifests/UART, capture bytes and hashes. Full acceptance remains red; passing historical criterion evidence cannot
compose an uninterrupted current merged-source pass. The final result follows.


## Final clean-source attempt: failed, acceptance remains red

After the audit-only commit, `~/.genos-codex/fulltest` ran on clean `207ad17`
with immediate lock acquisition at load 8.0. All host gates passed again,
including 700 kernel tests. Persistence creation completed in 29,904 ms and
remount passed. Serial input reached readiness at 29,641 ms and began receiving
the issued fresh challenge, but its original 30,000-ms deadline expired before
the full command and reply completed (`challenge_issued=true, response=false`).
The UART ends with partial challenge input, without a guest failure marker.
`uptime` at inspection reported 12.67 / 13.13 / 12.19. The process exited 1.

The full output and all three final phase manifests/UART/QEMU logs are retained
in the same index. The unchanged earlier full retry passed this exact serial
gate in 27,392 ms. This supports timing sensitivity, but neither proves host
contention as the exclusive cause nor supplies current full acceptance. No
functional root cause was established, so no speculative kernel change, test
reduction or deadline extension was committed. Later gates were not reached
in this final attempt. A complete uninterrupted full pass remains outstanding.

Post-run documentation checks passed: the frozen console-progress audit, current
626-site unsafe-review coverage, local links in the edited roadmap and audit documents,
all retained file hashes (including decoded captures) and `git diff --check`.
