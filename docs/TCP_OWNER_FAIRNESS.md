# N1.3/N1.4 owner fairness qualification

This checklist qualifies the experimental single-interface IPv4 TCP profile,
with four handshake slots, four passive stream slots, two reservations per exact
process slot/incarnation, 128 application bytes and 256 transport receive bytes
per stream. It does not qualify the unfinished general TCP features in the
[N1.1/N1.2 matrix](TCP_REQUIREMENTS.md). Local QEMU uses x86_64 TCG on an ARM
macOS host, not KVM or a physical NIC.

## Close-out criteria and evidence map

Every row needs a passing retained run; source names alone are not evidence.
The [run index](evidence/n13-n14/index.json) identifies commands, source commits,
seeds, hashes and failures without replacing them with subsequent successes.

| Criterion | Implementation and retained regression | Result |
| --- | --- | --- |
| Combined per-owner memory/admission, exhaustion, failed construction, exact incarnation, cleanup and reuse | `network_fairness_tests.rs`: `owner_limits_combine_handshakes_streams_and_distinguish_incarnations`, `handshake_exhaustion_and_establishment_transfer_preserve_owner_budget` | Passed: [83-test transcript](evidence/n13-n14/closeout/extra-targeted.txt.gz), repeated in the clean full run. |
| Per-owner receive work shared across both transport arrays/callers, bounded overflow and next-tick recovery | Same file: `owner_ingress_work_is_shared_bounded_and_reclaimed_at_next_tick`, seeds `0x54130003`/`0x54130006`; `handshake_and_stream_share_ingress_credit_across_receive_callers` | Passed: seeds `0x54130003`/`0x54130006` in the [replayed capture index](evidence/n13-n14/closeout/host-captures.json); retained [guard-bypass failure](evidence/n13-n14/negative-control.txt). |
| Stalled/malicious peer retries and expiry do not postpone another owner's useful traffic | Same file: seeds `0x54130001`/`0x54130002`, duplicate SYN, slow readers, lost sends, reset, exact retry counts and reclamation | Passed: seeds `0x54130001`/`0x54130002` in the [replayed capture index](evidence/n13-n14/closeout/host-captures.json) and [test transcript](evidence/n13-n14/closeout/extra-targeted.txt.gz). |
| Active clients progress during continuous passive service without discarding another owner's frames | `network_active_tests.rs`: `active_tcp_progresses_while_passive_owners_remain_continuously_live`, twelve repeated two-owner advances during an active response, mailbox/collision regressions; `network_tests.rs`: `udp_reply_survives_passive_pump_and_active_scan_has_fixed_frame_budget`, expired ICMP mailbox regression | Passed: [test transcript](evidence/n13-n14/closeout/extra-targeted.txt.gz), repeated in the clean full run. |
| Pending SYN admission, handshake completion, retry and expiry remain fair under continuous lowest-cell refill | `network_fairness_tests.rs`: `pending_syn_refills_cannot_starve_another_listener_or_overwrite_queued_work`, `ready_handshake_refills_cannot_starve_other_completions_retries_or_new_syns`, seeds `0x54130004`/`0x54130005` | Passed: seeds `0x54130004`/`0x54130005` in the [capture index](evidence/n13-n14/closeout/host-captures.json); both fail against old dispatch in the [negative control](evidence/n13-n14/closeout/starvation-negative-control.json). |
| Real independent Ring 3 owners use validated coordinator identities and the NIC, with application and wire witnesses | Native network smoke, independent `OWNER.APP` and shell listeners; QEMU filter-dump capture and host protocol transcript | Passed: clean [native manifest](evidence/n13-n14/closeout/native-network/manifest.txt), [host witnesses](evidence/n13-n14/closeout/native-network/cross-owner-host.txt), [serial log](evidence/n13-n14/closeout/native-network/serial.txt), [NIC capture](evidence/n13-n14/closeout/native-network/cross-owner.pcap.gz) and [fragment analysis](evidence/n13-n14/closeout/native-network/wire-analysis.json). |
| Scripted loss, delay, corruption/truncation, duplicate ACK/data, slow reader, peer death and exhaustion have retained seeds and captures | Fixed fairness scripts plus `network_owner_schedule_tests.rs` generated campaign | Passed: all 70 fixed/generated seed captures in the [capture index](evidence/n13-n14/closeout/host-captures.json), [native NIC proof](evidence/n13-n14/closeout/native-network/wire-analysis.json) and [negative capture checks](evidence/n13-n14/closeout/capture-tests.txt.gz). |
| Longer mixed pressure repeats all reclamation checks across generated owner schedules | 64 seeds `0x54140000`–`0x5414003f`, 100 rounds/seed, 25,600 passive stream lifecycles | Passed: all 64 seeds complete 100 rounds in the [campaign transcript](evidence/n13-n14/closeout/extra-targeted.txt.gz); final-source execution captures are [hashed and retained](evidence/n13-n14/closeout/host-captures.json). |
| Clean-source complete regression passes without weaker checks/budgets | `cargo xtask test`, after committing implementing source | Passed on clean `c8bc2d3`: [result](evidence/n13-n14/closeout/full-result.json), [complete output](evidence/n13-n14/closeout/full-test.txt) and [phase artifact index](evidence/n13-n14/closeout/full-phases.json). |

Implemented with retained local evidence on clean source `c8bc2d3` (2026-10-26):
680 kernel host tests, 106 xtask tests and the complete locked system suite pass.
The source fixes admission starvation and handles fragmented child requests.
The [failed SDK-size run](evidence/n13-n14/closeout/full-sdk-failed.json) remains
retained; checked buffer lookup removes a linked panic path, keeping the child RX
segment at 1,509 bytes inside the unchanged 4,096-byte page. Targeted library/xtask
Clippy, formatting, source-context review and doc-link results are in the
[earlier check record](evidence/n13-n14/closeout/checks.json) and
[final harness checks](evidence/n13-n14/closeout/additional-checks.json). The earlier strict
kernel-binary Clippy result remains an unrelated baseline `if_same_then_else`
failure in `userspace_lifecycle.rs`, not a passing check. No N1.3/N1.4 criterion
remains open for this declared profile. N1.1/N1.2 and broader hardware, sustained
upstream saturation and wall-clock soak qualifications remain separate.

## Work and lifetime contract

`route_passive_segment` charges an exact known owner before its handshake/stream
state machine runs. The fixed eight-entry ledger allows eight visits per owner
per scheduler tick, across both arrays and all callers. Excess frames are dropped
without a response or state change. Cancellation and recreation in the same tick
do not refund credit; a full ledger denies a new identity until the next tick.
Parsing/classification still uses a global bounded receive path. Unowned SYNs,
IPv6 control frames and traffic dropped before reaching the guest are outside
this known-owner state-machine budget. No upstream packet delivery share or
resistance to a saturated external link is claimed.

Pending SYNs and handshake events share an eight-cell rotating service cursor.
A refill cannot postpone any occupied cell beyond eight passive admission polls;
the same bound covers retry/expiry visits under continuous completions. Full SYN
queues preserve existing entries and discard excess input. This is service of
already queued work; unowned traffic may still fill the fixed queue before a new
owner arrives. No delivery guarantee under arbitrary upstream flooding is claimed.

The active receive step scans at most eight frames per call. It routes passive
frames to their owners, and the passive pump retains at most one matching active
frame, preserving first arrival. Invalid checksums/tuples do not reserve that
cell. Cancellation, replacement and stop clear it; dequeue revalidates identity.
Active TCP ports avoid all existing passive ports with a bounded nine-candidate
search; passive admission refuses an active TCP port. The coordinator services
both classes on every advance. There is still one active operation globally;
this work does not create general concurrent active byte streams.

The existing scheduled SYN retry policy allows three transmissions and expiry
at tick 75 with regular polling. Lost passive data uses its existing RTO/backoff
and three-transmission budget. Idle receive sessions expire after 200 ticks
without useful progress; duplicate data/SYNs cannot buy lifetime. Responsive
persist or useful traffic may retain a session; no absolute session-age limit
is imposed on progressing connections. Queues and per-owner visits stay bounded.

## Reproduction

From a clean committed source tree:

```sh
GENOS_TCP_CAPTURE_DIR=/tmp/genos-n13-captures cargo test -p kernel network_transport -- --nocapture
cargo clippy -p kernel --lib -- -D warnings
cargo fmt --all -- --check
python3 tools/check_docs.py
~/.genos-codex/fulltest cargo xtask test-network
~/.genos-codex/fulltest
```

Host captures record synthetic scheduler ticks. The separate QEMU filter-dump
records actual guest NIC frames; its timestamps are emulator timestamps rather
than a latency qualification. Generated seeds identify deterministic schedules,
not random fuzz discovery. The mixed-pressure campaign is repeated synthetic
time, not a multi-day wall-clock soak. N1.3/N1.4 do not require Linux/KVM,
physical hardware, an independent reviewer or a particular multi-day duration;
those remain separate roadmap qualifications.

## Review and rollback

The change adds fixed static metadata and one frame mailbox; no per-packet
allocation, ABI or disk format changes. Safe callers continue to run under the
existing IRQ-masked network owner. The child probe owns disjoint process-local
fields. Its accumulated receive offset remains at most 17 before each buffer
slice; WouldBlock preserves it, and EOF/error reaches socket cleanup. The native
host deliberately splits the 17-byte request; the capture checker requires both
ordered fragments on the same live child flow before its echo and owner overlap.
The three existing unsafe constructs are unchanged; the reviewed context retains
private-process ownership, disjoint buffer/status references and no escaping
references. The bounded cursor uses checked fixed-array indices and adds no
unsafe constructs. The final safe harness regressions exercise same-owner
handshake/stream credit through both receive paths, and repeated useful traffic
from two owners during active progress; their source-context refresh changes no
unsafe site or production caller. Reverting returns to active/passive mutual
exclusion; preserve the new scripts if changing dispatch, budgets or ownership.
