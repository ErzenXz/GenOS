# Merged foundation checkbox audit

The comparison is `git diff bfe35968c6c4fd04ae840e71377f7b518981976e -- ROADMAP.md`,
reviewed after merges BM-close-f6.2, BN-close-f6.4 and BO-close-f4 at clean
`ed11652ba500b5516d88eb2cf65ad8beaaa7e702`. Only **F6.4** changed from `[ ]` to
`[x]`. F4.1, F4.2 and F6.2 remain open; their partial work does not close their
remaining criteria. F6.4 can remain checked for the finite local scope in its text.

## F6.4 criterion audit

The [acceptance checklist](FAULT_SCHEDULES.md#acceptance-checklist) and
[retained index](F64_CLOSE_OUT_EVIDENCE.json) provide commands, source identities
and raw passing outputs. Source assertions were inspected rather than treating
an evidence index or a test name as proof.

| Roadmap criterion | Actual production paths exercised by retained passing tests |
| --- | --- |
| Allocation | `ownership_schedule_tests.rs`: Heap/FrameAllocator/Ledger map cutoffs, twice-failed rollback, exhaustion, exact accounting and reuse |
| Copy failure | `ownership_schedule_tests.rs`: StreamPool authority validation and Plan page resolution; both page failures twice, unchanged bytes and later success |
| Cancellation | Ownership and network schedules: canceled/rearmed waits, stale-token denial, UDP/TCP replacement and owner cleanup; real process/VFS cancellation transcript |
| Partial I/O and power loss | `storage_schedule_tests.rs`: torn writes, partial/reordered flushes, power cuts, independently decoded recovered namespaces |
| Corruption/loss/reordering/zero window | `network_schedule_tests.rs`: actual packet parsers and TCP state machine, lost head/reordered tail, exact delivery, zero-window non-advance, repeated failed retransmission and cleanup |
| IRQ | `irq_schedule_tests.rs`: ExecutionState/InputState/Clock delayed delivery, nested/order/borrow refusal, FIFO/drop oracle, saturation and exact replay; retained F5 VM entry proofs |
| Device reset | `device_reset_schedule_tests.rs`: VirtioNet fail/stop, last-poll completion/timeout, repeated terminal failure, no further I/O/DMA mutation or permanent-claim reuse |
| Recovery failing again | Storage schedules fail reads and repairs twice; `recovery_schedule_tests.rs` combines stream copy/cancellation with two failed restores, successful recovery, remount, cleanup and exhausted retry budget |

All 1,419 indexed artifact SHA-256 values matched local retained files. All 198
compressed storage images reconstructed with their recorded lengths and hashes.
Every criterion reference exists. New schedule modules match the previously
executed `dbf9372` source; retained output records 24 passing tests selected by
`the schedule filter` (including existing scheduler/task tests), and a passing
full suite. The merged run additionally executes those schedules in the ordinary
kernel library suite. Physical power loss/DMA, SMP, arbitrary interleavings and
long-run qualification remain explicitly outside this finite local item.

## Merged-run failure investigation

The first full run on clean `ed11652` passed 586 kernel tests and all 52 CPU
protection probes, then reported a validation-pipeline deadline at step 122.
Replaying its serial log through the unchanged Proof reached all 122 steps,
including the final fence: this was a terminal observation-window deadline race,
not evidence of a missing guest response or an established semantic merge defect.
The untimestamped serial log cannot establish exact final-response timing.

The harness correction keeps the 90-second proof admission deadline, rejects
responses dequeued at/after it, and then requires the complete existing
0.5-second trailing-failure observation window, draining queued output before
acceptance. Independent redirected-byte, checksum, generation and cleanup
checks remain mandatory. Regression tests replay actual Proof transcripts for
timely, missing and late final evidence, plus trailing panic, duplicate evidence
and serial termination. No guest tests, scenarios or assertions were removed.

Full-run stdout and the original failure evidence are retained locally under
`build/merge-batch-audit/` and `build/pipeline-evidence/1792500487120681000/`.
