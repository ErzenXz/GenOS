# DF/DG/DH/DI/DJ merged criterion audit — October 27–28

Compared `ROADMAP.md` against pre-batch `e98ad27e5002b548e065832c8eba064522276abd`.
The starting clean merged HEAD was `82d74afe65d2a9a2ac22bc69b7b79a09c4037bbe`.
Only **F5.4** changed from unchecked to checked. F5.2, F7.2, SEC4/SEC5,
N2.1–N2.4 and full C3 job control remain Partial with their missing criteria.

## Skeptical checkbox review

F5.4 retains passing local evidence for every named criterion at its explicit
finite single-BSP scope. No checkbox needs reverting. The source review checked
actual fixture assertions and ownership paths, rather than accepting success
marker names alone. The [criterion map](CPU_LOCAL.md#f53-and-f54-acceptance-checklists)
links the raw fixtures, manifests and transcripts.

| F5.4 criterion | Retained passing evidence and assertion reviewed |
| --- | --- |
| Delayed/nested delivery during allocation | `evidence/f5/guards/delayed-allocation/` checks 64 allocations under real pending PIT and nested IF preservation; `evidence/f5/memory/irq-deferred/` checks the allocator-borrow pending keyboard byte. Host tests cover exhaustion and stale release. |
| Context changes and ownership | `evidence/f5/context/context/` retains 128 contexts, both caller IF states, eight publication/CR3/retirement windows with real pending IRQ0, actual CR3/slot assertions, retired pointers and exact ten-frame reclamation. |
| Request cancellation and forward progress | `evidence/f5/cancellation/cancellation/` retains 36 nested schedules spanning three protocols, close/shutdown/kill, before/after cleanup and both IF states. Forged/stale authority and slot reuse are denied; each phase requires preemption, subsequent PIT progress, empty publication and exact frame/process baseline. |
| Nested hardware entry | Real #PF/NMI/#MC and same-IST/reentry fixtures in the F5.1 map retain terminal containment. Recoverable arbitrary nesting is explicitly outside the admitted policy. |
| Device completion, cancellation, reset and ownership | `evidence/f5/device-dynamic/device/` retains 128 real used-ring completions under nested masking and both IF states, Busy denial, PIT/MSI-X progress and cancelled completion 129. Observed reset reclaims exactly one dynamic TX page, clears the descriptor, retains queue/RX DMA and denies stale retirement/republication over sixteen retries. Current production device/memory/architecture paths and fixture match campaign `65ee9e1`. The full suite also reruns this live fixture on the merged source. |

`python3 tools/retain_f5_evidence.py --verify` passes all 39 cases. The device
parser's five negative/positive tests and fourteen retention tamper/mutation tests
pass. Arbitrary interleavings, physical DMA and sustained latency remain outside
this bounded claim. `python3 tools/console_progress.py` reports **77/100**:
51/60 foundations, 6/8 storage, 18/19 applications/terminal, 2/13 qualification.

## Combined-source execution and fixes

The first invocation stopped before tests because the sandbox protected the
shared Cargo cache. Subsequent invocations used a temporary writable APFS clone;
the shared cache was not modified.

Two clean full attempts on `82d74af` reached the unchanged 30-second serial-input
deadline with both the challenge and response observed. Ready times were 29.234
and 29.024 seconds, leaving too little time for uname, a fresh challenge and the
required 500 ms stable completion. `uptime` after the misses was respectively
5.80 / 8.96 / 8.69 and 6.22 / 7.69 / 8.26. The same deadline failure also has
retained pre-batch evidence; no startup semantic merge conflict was found.

Commit `3407290` removes measured redundant host work: append-only transcript
assessment is reused only on idle polls, every newly drained batch is fully
rechecked, and marker keys are parsed once per assessment. The actual 151,384-byte
failure transcript took 3.845 seconds for 100 assessments before, 2.274 afterward.
All 17 contract tests and six runner tests passed; a new real-child late-panic
case ensures idle reuse cannot hide a subsequent contradiction. Budgets, required
proofs, failure checks and settling are unchanged.

The first host evidence refresh passed all tests but concurrent subprocess output
interleaved two result lines, which the strict F7.2 checker correctly refused.
A single-thread rerun then reproduced four update checkpoint timeouts: pretty
libtest prefixes shared the exact checkpoint line. Commit `a1f3c88` uses terse
child output to preserve the checkpoint protocol and captures relative-provision
child output to prevent parent result-line interleaving. All four actual SIGKILL
matrices then passed with one thread; checkpoint bounds, SIGKILL, signal=9,
trust/recovery and filesystem assertions remain unchanged.

The [host protocol capsule](evidence/df-dj-merged/host-protocol/) retains the raw
before/after records and all five passing host suites on clean `911b762`.
All 719 unsafe site records remain unchanged; only reviewed source identities
were refreshed. All 145 F7.2 proofs now reference the new clean execution.
The earlier [host refresh](evidence/df-dj-merged/host-refresh/) remains raw and
unchanged, including the interleaved line. F7.2 remains Partial.

The next full run on clean `80137d1` passed every host gate, storage/network,
SDK, every allocation cutoff, all 188 CPU/profile protection cases, normal/release/
recovery boots, session recovery, scripting in both modes and normal pipelines.
Validation pipelines then exhausted the original 90-second cumulative deadline
at step 88/122; `uptime` was 10.27 / 10.19 / 12.46. Its unchanged locked
`test-pipelines` retry passed normal mode but missed validation at step 101/122
(load 15.15 / 11.73 / 12.50). Raw records are retained in the
[input-dispatch capsule](evidence/df-dj-merged/input-dispatch/).

The transcripts showed forward progress through fence replies and input for the
next command, not stuck cleanup. The terminal loop delivered one key and woke
its owner but dispatched only when the 100-Hz tick changed, imposing another
timer wait per input byte. Commit `d60567b` permits the existing four-batch
round-robin burst after an actual input event as well as a timer change. It uses
the real current tick and preserves ownership, coordinator gates, bounded work,
sleep/socket deadlines and every test. The per-event dispatch policy is documented
in `scheduler.rs` and `PIPELINES.md`. Ten scheduler tests pass. Production headless
transcript handling already supports repeated dispatch at the same tick.

On clean `566830e`, all five host suites and both 122-step pipeline workflows
pass with the original 90-second budgets, exact redirected file contents and
frame/cleanup assertions. All 145 F7.2 proofs reference this new host execution;
all 719 unsafe site records remain identical. This targeted result did not
replace the required next full run.

The final uninterrupted locked `cargo xtask test` **passed with exit code 0** on
clean `9b7313aba098a4862b1e131f093bb5423c5d4d55`, clean before and after.
The [result/source identity](evidence/df-dj-merged/final/result.json),
[complete output](evidence/df-dj-merged/final/full-test.txt) and
[hashed raw artifacts](evidence/df-dj-merged/final/index.json) retain this run.
All 763 kernel, 16 growth-provider, 72 shell, 149 xtask and eight importer tests
passed, along with the remaining ABI/bootloader, Python and live fixture gates.
Storage/network/SDK, every process-construction allocation cutoff, all 188
CPU/profile mapping cases, normal/release/recovery boots, session recovery,
scripting and pipelines in both modes, console modes, power cases, the final
console workflow and HVM matrix passed in that single invocation.

Only evidence/status documentation follows this tested commit. No executable
source, tests, deadlines or required checks changed afterward. F5.4 stays checked;
no newly checked item was reverted. F5.2, F7.2, SEC4/SEC5, N2 and full C3 job
control remain Partial. The roadmap count is 77/100, not a stability claim.

Raw transcripts preserve their original carriage returns, prompts and trailing
spaces so their recorded hashes remain replayable; they are not normalized prose.
