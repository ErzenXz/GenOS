# Bounded IPv4 TCP requirement-to-test matrix

N1.1/N1.2 remain **Partial** under the [roadmap status language](../ROADMAP.md#status-language).
N1.3/N1.4 have scoped [retained owner-fairness evidence](TCP_OWNER_FAIRNESS.md).
This matrix tracks the declared IPv4 accepted-stream profile in
[Networking](NETWORKING.md), not every requirement in RFC 9293 Appendix B.
The [requirement-ID checklist](TCP_REQUIREMENT_CHECKLIST.md) now inventories all
119 distinct RFC 9293 Appendix B IDs, including active-open and compatibility
clients, and companion timing/congestion criteria. Unchecked implementation and
criterion-specific evidence remain open. A profile limitation does not waive a mandatory TCP rule
or establish RFC conformance.

The [current host additions](#current-host-coverage-additions-2026-12-27) supersede older implementation notes. The [compiled-test traceability matrix](TCP_TRACEABILITY.md) maps the TCP topics to specific source and tests.

The profile has four global passive handshake slots and four stream slots,
with a two-slot per-process-incarnation ceiling. Each stream has a 128-byte
send queue with a contiguous transmitted prefix, a 128-byte delivery buffer and sparse
reassembly for up to 128 payload bytes at arbitrary positions within the
256-byte receive window. Receive payload storage is at most 256 bytes;
larger streams progress through repeated bounded application operations.
Host tests compile the actual `network.rs` with a memory Ethernet device in
[network_transport_tests.rs](../kernel/src/network_transport_tests.rs).
They exercise frame parsing and checksum validation, not NIC DMA or IRQs.

References: [RFC 9293](https://www.rfc-editor.org/rfc/rfc9293.html),
[RFC 6298](https://www.rfc-editor.org/rfc/rfc6298.html), and
[RFC 5681](https://www.rfc-editor.org/rfc/rfc5681.html).
Sections below identify the source rules; they do not imply that all rules in
each section are covered. Code owners are functions, not individual developers.
All test names below are in [network_tests.rs](../kernel/src/network_tests.rs)
unless identified otherwise. The [2026-10-21 follow-up](#n11n12-follow-up-2026-10-21) and October 26 slices below
supersede older one-interval, fixed-persist and single-publication descriptions; dated earlier runs
below retain their original scope. No complete TCP conformance is claimed.

| Requirement / reference | Code owner in [network.rs](../kernel/src/network.rs) | Positive and negative regression cases | Scope and remaining criteria |
| --- | --- | --- | --- |
| Header bounds, checksum and tuple admission: 9293 §3.1, §3.10.7 | `decode_passive_segment`, `pump_passive_rx`; `net::parse_tcp` | `checksum_corruption_and_foreign_tuple_never_change_stream_state` feeds every frame truncation, a corrupted checksum and a foreign port; valid packet delivery in `duplicates_are_acknowledged_without_duplicate_delivery` | Bounded IPv4 admission. OPTIONS adds structural EOL/NOP/MSS/unknown-TLV validation and malformed-length nonmutation through active/passive decoders. Negotiated option semantics and reserved/control-bit combinations still need a complete audit. |
| Passive SYN/ACK admission: 9293 §3.5, §3.10.7 | `start_tcp_passive`, `handle_handshake_segment` | `net::tests::passive_tcp_handshake_requires_exact_bounded_packets` checks valid SYN/final ACK and wrong sequence; QEMU `USER_SOCKET_PASSIVE_LISTEN_READY` through accepted-child markers exercises real handshake | Full SYN-RECEIVED retransmit/reset and early-data fault matrix remains open. Active open is a separate bounded transaction. |
| Cumulative sequence and ACK arithmetic: 9293 §3.4, §3.10.7.4; timer restart: 6298 §5.3 | `sequence_in_window`, `handle_stream_segment` | `sequence_wrap_preserves_order_and_exact_send_completion`; `forged_ack_cannot_change_peer_window_or_complete_send`; new `partial_ack_retransmits_only_suffix_across_wrap_and_wire_faults` and `partial_ack_cannot_ack_unsent_bytes_or_postpone_with_duplicates` | New slice retires only an acknowledged prefix within the outstanding flight and retransmits its suffix; duplicate/old ACKs do not restart its timer and ACKs cannot consume queued unsent bytes. Window-growth multi-publication is covered by FLIGHT below; MSS segmentation and fast retransmit now have bounded cases below. |
| Ordered reassembly and duplicate suppression: 9293 §3.8, §3.10.7.4 | `handle_stream_segment`, `consume_tcp_passive_stream_receive` | `duplicates_are_acknowledged_without_duplicate_delivery`; `deferred_data_and_fin_wait_until_every_gap_closes`; `overlap_cannot_deliver_conflicting_deferred_bytes` | SPARSE regressions in the checklist hold arbitrary disjoint intervals within 128 queued payload bytes, retain first arrivals and ordered FIN, and recover from full storage without eviction. Passive gap/overlap/wrap and advertised right-edge cases are covered. General active reassembly remains open. |
| Receive window accounting and FIN admission: 9293 §3.8.6, §3.10.7.4 | `receive_window`, `send_stream_ack`, `handle_stream_segment` | `full_receive_window_reopens_after_consumption_without_losing_bytes`; `fin_waits_for_an_open_receive_window` | The passive advertised right edge stays fixed across sparse arrivals/FIN and advances on application consumption, including zero when both payload budgets are occupied. Dynamic receive capacity and broader peer-window-shrink/update ordering remain open. |
| Peer zero window / persist: 9293 §3.8.6.1 | `poll_tcp_passive_stream`, `transmit_stream_flight` | `zero_window_defers_payload_and_reopening_resumes_exact_bytes`; `zero_window_persists_with_bounded_probes_and_releases_its_slot` | PERSIST regressions probe the first owned unsent byte, retire only a validated ACK of that byte and keep responsive zero-window peers alive without RTT/cwnd growth. Silence, invalid replies, cancellation and transmit failure clean up. CONTRACT below adds passive zero-window contraction with ordinary data outstanding; async persist is covered below. Synchronous polling remains finite. |
| Half-close and orderly FIN sequencing: 9293 §3.6, §3.6.1, §3.10.7.4 | `handle_stream_segment`, `start_tcp_passive_stream_close`, `poll_tcp_passive_stream` | `deferred_data_and_fin_wait_until_every_gap_closes`; `no_data_or_second_fin_is_admitted_after_peer_eof`; QEMU concurrent clients half-close, receive guest FIN and require EOF | Peer-first half-close is exercised. Local-first half-close and simultaneous-close scripts now exist; see close-out evidence below. See current crossed-open and accepted-stream TIME-WAIT tests below. Reboot protection remains open. |
| Reset validation and isolation: 9293 §3.5.2–3.5.3, §3.10.7.4 | `handle_stream_segment`, `cancel_tcp_passive_stream` | `reset_requires_exact_receive_sequence_and_challenges_in_window_guess`; `cancellation_and_reset_leave_sibling_stream_usable` | Exact receive-sequence RST is accepted, in-window guess challenged, old RST ignored. Challenge ACK is bounded per tick. Broad reset generation/all-state tests and independent rate-policy evaluation remain open. |
| RTT sampling, retransmission and exhaustion: 9293 §3.8.1, §3.10.8; 6298 §2–§5 | `handle_stream_segment`, `poll_tcp_passive_stream` | `retransmitted_ack_does_not_supply_an_ambiguous_rtt_sample`; `slow_reader_does_not_stop_outbound_retransmissions`; new `partial_ack_preserves_retry_budget_and_cleans_up` | Passive data uses SRTT/RTTVAR, 100 Hz units, a one-second minimum and sixty-second ceiling with exponential backoff. Karn exclusion and original-flight retry history survive partial ACKs. Async timers and SYN-loss fallback are covered below. Passive handshake timing, FIN sampling and broader loss qualification remain open. |
| Congestion response: 9293 §3.8.2; 5681 §3.1–§3.2 | `handle_stream_segment`, `poll_tcp_passive_stream` | QEMU sustained first-response loss checks `NETWORK_REGRESSION_BUDGET_OK` congestion counters; new partial-ACK tests check one growth event per completed original flight | Bounded cwnd/ssthresh response exists. The fixed queue and aggregate retry history limit general flight behavior; bounded fast retransmit is covered below. Complete RFC 5681 validation remains open. |
| Abort/cancellation, timeout and resource ownership: 9293 §3.9.1, §3.10.5, §3.10.8; local engineering contract | `cancel_tcp_passive_stream`, `poll_tcp_passive_stream`, `start_tcp_passive_stream` | `stream_capacity_exhaustion_is_bounded_and_reusable`; `cancellation_and_reset_leave_sibling_stream_usable`; new `partial_ack_cancellation_and_transmit_failure_release_slots` and `partial_ack_preserves_retry_budget_and_cleans_up` | Slot cleanup and sibling isolation are bounded invariants. Transport host tests do not independently prove the process incarnation/capability boundary; retain ABI/process and QEMU tests as well. |

## Valid unsupported traffic versus malformed input

Bad TCP data offsets, truncations and checksum failures are malformed and are
dropped before stream mutation. A checksum-valid foreign tuple has no authority
over an existing stream. Valid traffic that exceeds a fixed receive/window or
reorder budget is a capacity/profile case, not inherently malformed TCP.
Decoded checksum-valid segments (payload at most 1400 bytes) larger than the
delivery buffer now fill the available bounded receive storage and ACK only
admitted contiguous bytes; an unadmitted suffix/FIN remains the sender's retry responsibility. Sparse overlaps retain first accepted bytes. New positions exceeding the
128-byte reorder payload budget receive the current cumulative ACK for retry;
held bytes are never evicted. Active/handshake timing and active window handling remain interoperability gaps.
Passive outstanding-flight contraction now has CONTRACT evidence below.

SACK, timestamps, window scaling, ECN, urgent-data semantics, path-MTU adaptation,
and negotiated extension semantics are outside the declared
implementation evidence. Bounded structural option walking is implemented. Optional negotiated extensions must be distinguished from mandatory
base behavior during the remaining RFC Appendix B audit. Unqualified handshake timing is an implementation gap. IPv6 application streams remain unsupported.

## Reproduction and retained cases

Run `cargo test -p kernel network_transport` for the host wire/state-machine
suite. Then commit the complete change and run `cargo xtask test` on its clean
source tree; that includes real VirtIO/QEMU verification. Targeted local result: 20 host wire tests passed; output is retained in
`build/tcp-host-tests.log`. The ordinary-sequence regression fails against
baseline `9e42015` at the expected prefix-progress assertion with seed
`0x9293_0001`; output is retained in `build/tcp-partial-ack-baseline-failure.log`.
`cargo xtask test` passed on clean implementing commit `7a01ecd` (2026-10-19),
including 324 kernel host tests, the deterministic and production network boots,
storage/terminal phases, standalone SDK, allocation rollback, six CPU protection
probes and normal debug/release boots. Full output is retained in
`build/tcp-full-test.log`; phase logs/manifests are under `build/`.
`cargo fmt --all -- --check` and production-library strict Clippy also passed.
The broader `cargo clippy -p kernel --lib --tests -- -D warnings` encounters the
unchanged `drop_non_drop` test lint at `kernel/src/permanent_dma.rs:102`;
this TCP change does not alter that file or suppress the lint.

The new scripted partial-ACK wire regression retains deterministic case seeds
`0x9293_0001` (ordinary sequence space) and `0x9293_0002` (sequence wrap).
These identify fixed scripted regression inputs, not a random coverage campaign
or discovered fuzz failures. The script includes loss of the full ACK, ACK reordering, duplication,
checksum corruption and suffix retransmission.
Keep both case seeds and assertions when fixing future failures. Existing named
tests retain their concrete packet bytes, sequence values and scheduler ticks.

No ABI, storage format, transport slot or buffer budget changes. Rolling back
the implementing change restores the prior whole-flight-only ACK behavior;
there is no on-disk migration.


## N1.1/N1.2 close-out attempt (2026-10-20)

This dated bounded implementation slice is superseded where stated by the
2026-10-21 follow-up below; both roadmap items remain **Partial**.
No external hardware/reviewer/wall-clock dependency explains the remaining
software work. The exhaustive [criterion checklist](TCP_REQUIREMENT_CHECKLIST.md)
separates optional extensions from missing mandatory behavior, including active
reset/close authority, options/MSS, urgent processing and ISN/lifetime rules.

| Implemented criterion | Retained production source regression |
| --- | --- |
| [x] Trim duplicate prefixes without losing a new suffix or FIN, including wrap | [reassembly tests](../kernel/src/network_reassembly_tests.rs): `old_prefix_retransmission_delivers_only_new_suffix_across_wrap`, `fin_after_duplicate_prefix_and_fin_before_gap_close_are_not_lost` |
| [x] Merge contiguous deferred overlaps with first-arrival bytes, ordered EOF and wrap | Same file: `merging_deferred_overlaps_retains_first_bytes_and_fin`; original `overlap_cannot_deliver_conflicting_deferred_bytes` now requires progress instead of declined overlap |
| [x] Admit a large valid segment up to the existing 256-byte receive capacity without reset/early FIN | Same file: `oversized_valid_segment_fills_bounded_window_without_reset_or_early_fin` |
| [x] Decline disjoint/over-capacity unions without evicting bytes; cancellation and reuse clear state | Same file: `disjoint_and_over_capacity_merge_cannot_evict_held_bytes`; existing exhaustion/cancellation scripts remain |
| [x] Passive data first/subsequent SRTT/RTTVAR samples, tick rounding, one-second floor and sixty-second cap | [estimator](../kernel/src/tcp_timing.rs): three numeric/overflow tests; [wire timing tests](../kernel/src/network_timing_tests.rs): `wire_ack_samples_follow_srtt_rttvar_and_one_second_floor` |
| [x] Passive data Karn exclusion across partial ACKs, no early retransmission, backoff, retry exhaustion and slot/device-failure cleanup | Same wire file: `wire_karn_partial_duplicate_future_ack_and_recovery`, `wire_timeout_budget_cleans_up_and_device_failure_does_not_keep_timer` |
| [x] Local-first receive after FIN ACK, FIN sequence wrap, simultaneous FIN, bad/duplicate ACK and FIN, exhaustion/sibling isolation | [close tests](../kernel/src/network_close_tests.rs): `local_first_close_preserves_receive_half_and_wraps_fin_sequence`, `simultaneous_close_waits_for_exact_fin_ack_and_retransmits_fin`, `fin_retry_exhaustion_releases_only_its_slot_and_allows_reuse` |
| [x] Initial FIN advertises current free receive storage and current RTO; failed transmit enters failure cleanup | Same file: `initial_fin_preserves_receive_window_and_current_retransmission_timer`, `failed_fin_publication_can_be_cancelled_without_retaining_owner_budget` |
| [ ] Remaining N1.2 acceptance | Multiple outbound flights, general disjoint reassembly, simultaneous open, TIME-WAIT/2MSL and tuple reuse, indefinite responsive persist, SYN-loss fallback/handshake/active timing, complete RFC 5681 congestion control, and active/compatibility correctness listed in the checklist |

The PIT is configured at nominal 100 Hz (`interrupts::init_pit_100hz`); passive
data RTO is initially 100 ticks, with conservative fixed-point SRTT/RTTVAR and
bounded exponential backoff to 6000 ticks. Three transmission attempts remain the
resource policy. This changes timing, not queue/slot/ABI capacities. SYN and
active paths retain their earlier timers; no full RFC 6298 transport claim follows.
The fixed idle timeout remains 200 ticks. Fairness seed `0x5413_0002` now runs
chronologically through tick 702: reset still occurs at 180, stalled readers
still expire at 202, and the independent lost send exhausts at 702. No retry,
idle, packet-work or QEMU regression budget is relaxed. The partial-ACK sibling
now sends/consumes useful bytes every 100 ticks so its continued lifetime is
independent of the longer retry timer.

Reproduce with `cargo test -p kernel network_transport`, `cargo test -p kernel
tcp_timing`, `cargo clippy -p kernel --lib -- -D warnings`, and
`cargo fmt --all -- --check`. Targeted result: 49 wire/state-machine tests and
three estimator tests pass; formatting, production-library Clippy, documentation
links and diff whitespace checks pass. Retained [run index](evidence/n1-closeout/index.json)
and [targeted transcript](evidence/n1-closeout/targeted.txt) identify the commands.

Both clean-source `cargo xtask test` attempts on implementing commit `afd1c11`
passed 602 kernel, 93 xtask and 56 shell host tests, then stopped at the unchanged
30,000 ms no-NIC `serial-input` deadline before `GENOS_READY` (no challenge issued).
The preceding persistence phases passed in 37,758/53,596 ms and 37,652/47,135 ms.
A clean checkout of original baseline `ce0ce33` reproduces the same 30,000 ms
`cargo xtask test-serial` failure, before any TCP device/stream is used. This is
retained as an unrelated host/boot-budget failure; no full-suite pass is claimed
and no test/budget was relaxed. See [first full run](evidence/n1-closeout/full-test.txt),
[retry](evidence/n1-closeout/full-retry.txt) and
[baseline control](evidence/n1-closeout/baseline-serial.txt).

The direct `cargo xtask test-network` run on clean `afd1c11` passed its deterministic
VirtIO boot (run `1792503697288937000`, 43,053 ms), exact concurrent-client witnesses
and unchanged `NETWORK_REGRESSION_BUDGET_OK` marker: three retransmissions/congestion
events, one reorder, 256 bytes peak buffering and 1024 stream bytes. Production
fault-hook exclusion passed; its subsequent `network-without-http` boot also
expired the unchanged 30,000 ms budget before the prompt. The command therefore
exits 1, not success. [Network transcript](evidence/n1-closeout/network-test.txt)
and unmodified serial/manifest artifacts listed in the run index retain both
outcomes. Generated images and this worktree's `target/`/`build/` are removed
after retention; the text evidence stays tracked.

Rolling back restores the prior overlap rejection, oversized segment reset,
weighted timeout heuristic and initial-FIN behavior; no disk or ABI migration
is needed.


## N1.1/N1.2 follow-up (2026-10-21)

**Partial, local evidence.** The remaining software work is too broad to close
N1.1/N1.2 on this slice. No missing hardware, independent reviewer or multi-day
run prevents implementing it on this host. The exhaustive
[checklist](TCP_REQUIREMENT_CHECKLIST.md) remains authoritative for unchecked
criteria. The following narrower criteria have retained source regressions:

| Implemented criterion | Production source and retained regression |
| --- | --- |
| [x] Bounded option walk, unknown TLV continuation, EOL/NOP, unaligned MSS parsing, malformed-length rejection on shared active/passive decoder paths | OPTIONS in the checklist: four parser and three production wire/decoder tests. MSS is exposed on SYN; negotiation/emission/segmentation remains open. |
| [x] Arbitrary disjoint passive receive intervals within the existing payload budget, first arrivals, wrap, FIN ordering, no eviction and reclamation | SPARSE: five pure queue tests and three added production wire scripts, including all 128 disjoint singleton intervals, exact 256-byte recovery, cancellation/reset/reuse and sibling isolation. |
| [x] Passive advertised right edge cannot retreat as sparse bytes/FIN arrive or buffers transfer | `receive_right_edge`, `receive_window`, `consume_tcp_passive_stream_receive`; SPARSE wire scripts check cumulative ACK plus window across wrap and consumption. |
| [x] Responsive persist for passive queued sends without an ordinary outstanding flight; exact data-probe ACK ownership | PERSIST: four scripts cover twenty responsive probes into the sixty-second cap, no early probe, the first probe after a long RTO, invalid/unsolicited ACKs, silence expiry, one-byte ACK across wrap, failure/cancellation and sibling usefulness. This is deterministic tick evidence, not a ten-minute wall-clock run. |
| [x] Active reset/ACK admission and contiguous FIN correction; explicit compatibility overflow failure | ACTIVE: twelve wire regressions include SYN and synchronized resets, once-per-tick async challenges, missing/incorrect ACKs, gap FIN, corrupt/truncated/foreign frames, response capacity minus/exact/plus one, partial-response overflow, failed publication, retry exhaustion and reuse. |
| [x] Invalid active destination and passive SYN source denial before transmit/reservation | ACTIVE destination test and `invalid_passive_sources_cannot_reserve_slots_or_provoke_replies` cover zero/0-prefix, loopback, multicast/reserved and limited/local directed broadcast inputs; complete route/address policy remains open. |
| [ ] Remaining mandatory/profile acceptance | Multiple outbound flights and fast recovery; simultaneous open; TIME-WAIT/2MSL/tuple reuse and keyed/time-based ISNs; handshake/active/SYN-loss fallback timing; full congestion algorithms; zero-window contraction below existing flight; general active byte streams and reliable local FIN completion; MSS negotiation, urgent and application/IP controls plus all unchecked checklist rows. |

The sparse queue packs at most 128 payload bytes with per-byte sequence metadata;
it can hold 128 disjoint singleton intervals without an interval-count eviction.
The delivery buffer remains 128 bytes and no slot, ABI or payload budget grows.
Metadata grows by fixed sequence-position storage. Each insertion examines at
most 256 input positions and 128 held positions per candidate; this bounds work
but is not a performance qualification. ACK and application-delivery cursors stay
separate. Only consumption advances the advertised right edge.

Persist probes now carry the first owned unsent byte at SND.NXT. A probe response
may acknowledge that byte even before a normal flight starts. Such an ACK cannot
consume an unsent suffix, sample ambiguous RTT or increase cwnd. Valid zero-window
responses to outstanding probes renew the next-probe-plus-silence deadline;
unsolicited duplicate/invalid replies do not. Exponential probe spacing caps at
6000 ticks. Silence still expires; cancel/reset/device failure releases the slot.
An ordinary outstanding data flight that later sees a zero window still follows
normal retransmission/exhaustion and remains a separate open criterion.

Both active paths require ACK and the exact completed request acknowledgment
before admitting data/FIN. Compatibility FIN must follow contiguous accepted
payload, and response overflow returns `None` before acknowledging discarded
bytes (callers must discard any partial output). Async SYN resets must acknowledge
this SYN; synchronized resets require RCV.NXT, with at most one async in-window
challenge per tick. Compatibility ignores guessed resets. Payloads above the
1400-byte owned-decoder bound are dropped without truncating the FIN position;
this is a profile capacity case, not malformed TCP.

Reproduce with `cargo test -p kernel network_transport`, `cargo test -p kernel
net::tests`, `cargo test -p kernel tcp_reassembly`, `cargo test -p kernel tcp_timing`,
`cargo clippy -p kernel --lib -- -D warnings`, `cargo fmt --all -- --check`, and
`python3 tools/check_docs.py`. The [targeted transcript](evidence/n1-followup/targeted.txt) retains 72 transport,
nine parser, five sparse-queue and three estimator passes plus strict production
library Clippy, formatting, links and whitespace checks. The
[follow-up run index](evidence/n1-followup/index.json) records the committed-source
full `cargo xtask test` result when available.

The initial clean `3222c18` full gate stopped before host tests because the
unsafe-review source-context manifest still pinned pre-change safe TCP source.
The changed safe parsers/transport/callers and sparse queue were reviewed; all
621 unsafe construct digests, context text and semantic obligations are unchanged.
Six unchanged host I/O stubs in `lib.rs` move one line due to module registration;
only those record locations and inventory/context source identities were refreshed.
No check was suppressed. The
[preflight transcript](evidence/n1-followup/preflight-context.txt) retains that
failure separately from the subsequent full gate.

The next full gate on clean `b093002` passed 666 kernel tests, then the
xtask network-architecture test rejected its obsolete `DeferredTcpSegment`
source-name check (102 other xtask tests passed). The architecture test now
requires the actual sparse queue field, unchanged 128/256 payload/window bounds
and independent ACK/delivery methods. Its checks were updated for the refactor;
no behavioral regression, proof, timeout or budget was removed. The
[transcript](evidence/n1-followup/preflight-queue-check.txt) retains this failure.

The complete clean-source `cargo xtask test` passed on
`98ff6747b0d7b2ffa7cf355d19e1ec6e91ec44c5`, 2026-10-21 03:35:43–04:13:45 UTC:
666 kernel, 103 xtask and 56 shell host tests; both VirtIO network variants;
SDK and allocation rollback; all 188 CPU mapping-access cases; normal debug/release
and recovery boots; session/recovery-transfer, scripting, both pipeline modes,
console modes, power and final console workflow. See the
[full transcript](evidence/n1-followup/full-test.txt),
[command identity/result](evidence/n1-followup/full-test.json) and
[artifact hashes/run index](evidence/n1-followup/index.json).
Full-run network phases `1792553908090348000`/`1792553944511825000` passed in
30,722/24,537 ms under their unchanged 120,000/30,000 ms deadlines. The retained
raw serial bytes match their original manifest hashes; the deterministic phase
keeps three loss retransmissions/congestion events, one reorder, a 256-byte peak
receive payload budget and 1024 stream bytes.

An earlier full run of the same clean `98ff674` stopped before TCP scenarios:
the initial DNS UDP request timed out, the shell exited 241, and its replacement
produced a second `USER_SOCKET_UDP_TIMEOUT` proof. The
[failure transcript](evidence/n1-followup/network-failed-full.txt) and serial bytes
remain retained. Original baseline `a9ce0fc` passed the
[same network command](evidence/n1-followup/baseline-network.txt), as did the
[unchanged-current retry](evidence/n1-followup/network-retry.txt), followed by the
complete full-suite pass above. The transient failure's root cause is not
established; no proof, retry policy or deadline was relaxed. This is local TCG
evidence, not remote integration or full TCP-profile closure.

The final retention commit changes documentation/evidence only; executable source
and reviewed source identities match the successful `98ff674` run. This
worktree's generated `target/` and `build/` are removed after evidence retention.

Rollback restores one deferred interval, shrinking free-space windows, timer-only
persist expiry, tuple-only active resets and compatibility truncation behavior.
There is no disk/ABI migration. Preserve regression scripts if reverting.


## Cross-owner budget scripts (N1.3/N1.4)

The transport now enforces the two-slot ceiling over both handshake and stream
arrays, keyed by exact process slot/incarnation. `RuntimeCoordinator` supplies
that identity from the validated listener. This relocates the existing admission
contract into the state machine under test; it does not add owner identities
from packet fields or change the socket ABI. See
[the ownership decision](adr/0018-passive-tcp-owner-budgets.md).

All four tests below are in
[network_fairness_tests.rs](../kernel/src/network_fairness_tests.rs), compiled
against the production transport and `SocketSet`. The script drives application
queue transfers; it does not compile the live coordinator or run Ring 3 processes.
Distinct owners have distinct listener ports in the application script.

| Local contract / code owner | Retained scripted regression | Bound exercised and remaining scope |
| --- | --- | --- |
| Aggregate owner memory admission: `passive_owner_count`, both `start_tcp_passive*` functions | `owner_limits_combine_handshakes_streams_and_distinguish_incarnations`; `handshake_exhaustion_and_establishment_transfer_preserve_owner_budget` | Two reservations total per exact owner across listeners and both arrays; four slots in each global array. Wrong incarnation cannot spend another owner's count. Denial performs no transmit; transmit failure, cancellation, exhaustion and establishment transfer preserve/release counts. Process/capability identity validation still needs live multi-owner evidence. |
| Duplicate-SYN work/retry/lifetime: `handle_handshake_segment`, `poll_tcp_passive` | `duplicate_syn_flood_cannot_extend_retries_or_block_another_owner`, seed `0x5413_0001` | Two attacker handshakes each receive eight duplicates per tick while another owner completes handshake/send despite a corrupt ACK and duplicate ACK. Each attacker gets exactly three scheduled SYN-ACKs and releases at tick 75; slots can be reused. CPU time and ingress admission under arbitrary floods are not measured. |
| Slow application / dead peer / fair stream visits: `poll_tcp_passive_stream`, `SocketSet` queues | `slow_readers_cannot_starve_other_owner_retry_exhaustion_or_cleanup`, seed `0x5413_0002` | Four streams across two owners each fill a 128-byte application receive queue and 256-byte transport receive storage. Overflow fails without overwrite. Every unread event is visited within four polls; another owner's lost send exhausts after two retransmits, exact RST releases its sibling, duplicate data cannot extend the stopped readers' tick-202 idle expiry. Queued/in-flight sends, owner cleanup and all four slot reuses are exercised. Useful ongoing traffic may refresh idle expiry; this is not an absolute session-age bound. |

Replay and retain the host log and Ethernet captures from the worktree root:

```sh
mkdir -p build
GENOS_TCP_CAPTURE_DIR="$PWD/build" cargo test -p kernel network_transport -- --nocapture > build/tcp-fairness-host.log 2>&1
```

The capture hook runs on test failure too. Files are
`build/tcp-fairness-54130001.pcap` and `build/tcp-fairness-54130002.pcap`.
They contain the script's delivered and transmitted Ethernet frames with synthetic
one-second timestamps per scheduler tick, not wall-clock latency or NIC captures.
Packet bytes, sequence numbers, queue actions and ticks are retained in source;
these seeds identify fixed scripts, not discovered random fuzz inputs.

Local result (2026-10-19): all 27 transport tests and all 67 xtask unit tests pass;
formatting and diff whitespace checks pass. Restoring only the former duplicate-SYN
handler in the otherwise owner-aware implementation makes seed `0x5413_0001`
fail at `duplicate SYN extended lifetime`. That negative-control log is retained
in `build/tcp-fairness-before-fix.log`, with its PCAP under
`build/tcp-fairness-before-fix/`. The fixed scripts/log/captures are retained
under `build/`.

`cargo xtask test` passed on clean implementation commit `88001c7`
(2026-10-19): 439 kernel host tests, 67 xtask tests, ABI/shell unit tests,
storage and terminal phases, deterministic and production VirtIO networking,
standalone SDK, allocation rollback, all six CPU protection probes, normal
debug/release boots and recovery. Full output is retained in
`build/tcp-fairness-full-test.log`; phase logs and clean-source manifests are
under `build/validation-evidence/` and `build/normal-evidence/`.
`cargo clippy -p kernel --lib -- -D warnings` also passed, with output in
`build/tcp-fairness-clippy.log`. This evidence paragraph follows in a
documentation-only commit; no live multi-process network test is claimed.

The 2026-10-21 close-out extends this historical slice with shared receive
work budgets, active/passive dispatch, a generated mixed-owner campaign and
native multi-process capture. All N1.3/N1.4 acceptance criteria now have retained
evidence from clean `c8bc2d3`,
including shared handshake/stream ingress credit through both receive callers,
repeated two-owner traffic during active progress, and native NIC captures. The
current acceptance checklist and run map are in [owner fairness qualification](TCP_OWNER_FAIRNESS.md). The older
logs above describe their original source, not the later implementation.

Rollback restores coordinator-owned counting and the former duplicate-SYN behavior;
there is no storage or ABI migration. Retain the scripts when changing admission
or timers so the former lifetime failure remains reproducible.


## N1.1/N1.2 bounded outbound publications (2026-10-26)

**Partial, local host evidence.** FLIGHT in the [criterion checklist](TCP_REQUIREMENT_CHECKLIST.md)
adds eight production wire scripts in [network_flight_tests.rs](../kernel/src/network_flight_tests.rs).
The 128-byte owned send queue now publishes its unsent tail when a peer window
grows while earlier bytes remain outstanding. SND.NXT is SND.UNA plus the
transmitted prefix; each publication subtracts outstanding bytes from both the
peer window and cwnd. One scheduler pass publishes at most one new segment per
stream. A full initial window still sends the entire bounded queue in one packet;
this is not general MSS-driven segmentation or a larger application send API.

All publications share one cumulative-ACK byte range, oldest-byte timer and retry
budget. No extra packet payloads or flight-record allocation are needed. Timeout
may repacketize the timer-captured transmitted prefix (at most 128 bytes),
excluding queued unsent bytes and younger publications that have not aged one
RTO. An advancing ACK or window reopening captures the remaining prefix when
restarting its timer; append alone cannot enlarge the captured retry range. Partial ACKs preserve retries and restart only the remaining
prefix timer; later publications and duplicate ACKs cannot postpone it. Mixed
publication times conservatively suppress RTT sampling, as does retransmission.
Congestion growth remains one bounded event on draining the aggregate prefix;
this does not qualify RFC 5681 growth/fast recovery or per-flight RTT sampling.
Pure data/window/challenge ACKs and cancellation RST use SND.NXT, including wrap
and an outstanding FIN. The packet data/sequence expectations are independent
assertions against the real encoder/decoder and production state machine.

| Scoped criterion | Retained source regression |
| --- | --- |
| [x] Window growth emits several packets before any ACK; cumulative ACK crosses packet boundaries and wrap; final ACK stops retransmission | `expanding_window_publishes_multiple_segments_before_ack_across_wrap` |
| [x] Invalid/corrupt/old/duplicate ACKs cannot retire unsent bytes or buy timer lifetime; partial ACK and loss recover exact bytes; Karn is conservative | `multi_publication_ack_authority_loss_repacketization_and_karn` |
| [x] Full 128-byte queue, overwrite/close backpressure and duplex ACK/window/challenge sequence | `full_queue_segmentation_backpressure_and_duplex_control_sequence` |
| [x] Later publication failure adds no phantom bytes; cancellation/reset/retry exhaustion release only the owner and reuse clears bytes/history | `multi_publication_failure_reset_cancel_and_exhaustion_reclaim_owned_queue` |
| [x] Subtract outstanding bytes from cwnd independently of the peer window | `publication_subtracts_outstanding_bytes_from_congestion_limit` (numeric admission oracle; the current policy never produces this sub-MSS cwnd) |

Targeted commands/results are retained in [flight-targeted.json](evidence/n1-flight-followup/flight-targeted.json)
and its [transcript](evidence/n1-flight-followup/flight-targeted.txt). An attempted
offline run could not resolve the workspace's `tough` index entry; the normal
network-enabled commands use the pinned lockfile. The final slice has a
[clean-source full pass](#retained-final-slice-validation-2026-10-27). No ABI, byte quota, retry count or
QEMU deadline changes. Rollback restores the one-publication-at-a-time sender;
there is no persistent migration.

Still open: general segmentation/larger active and passive flights, simultaneous
open, TIME-WAIT/tuple reuse and ISNs, handshake/active timers and SYN-loss fallback,
full RFC congestion behavior, active window handling, general active streams/reliable close,
MSS/urgent behavior and every
remaining unchecked requirement. These are software gaps.


## N1.1/N1.2 outstanding-flight persist (2026-10-26)

**Partial, local host evidence.** CONTRACT in the [checklist](TCP_REQUIREMENT_CHECKLIST.md)
adds six production wire scripts in [network_persist_tests.rs](../kernel/src/network_persist_tests.rs).
A validated peer zero-window contraction now suspends ordinary data retries, even
with several publications outstanding. It retains the original transmitted-prefix
ACK limit, queued unsent bytes, retry history and RTO. One owned byte at SND.UNA is
probed after one RTO, then at doubling intervals capped at sixty seconds. Replies
to outstanding probes keep the fixed owner reservation alive; unsolicited,
foreign-sequence, corrupt or ACK-beyond-transmitted responses cannot renew it.
Responsive zero-window persistence is flow control, not a congestion loss event.

Reopening resumes the oldest-byte timer with the previous data retry count. Data
probed during persist supplies neither an RTT sample nor congestion growth on
ACK. ACKs may retire any previously transmitted byte, including beyond the one
probed byte, but cannot consume queued unsent tails. Delayed advancing ACKs
without a current probe response preserve the existing persist silence deadline:
neither a partial ACK nor draining the outstanding prefix may shorten it below
the next backed-off probe while unsent bytes remain. Silence, explicit
cancellation, reset and device failure reclaim the slot and bytes.

The existing partial-ACK regression now asserts the distinct persist-probe and
silence deadlines after contraction and the resumed ordinary timer after
reopening. It still rejects unsent ACKs and proves later duplicate ACKs cannot
restart recovery. No retry count, byte/owner budget or test deadline is relaxed.

| Scoped criterion | Retained source regression |
| --- | --- |
| [x] Responsive outstanding-flight contraction survives twenty probes through the cap, across wrap, then resumes exact retransmitted/queued bytes | `contracted_flight_persists_while_responsive_and_resumes_exact_prefix_across_wrap` |
| [x] Several publications retain cumulative/partial ACK authority beyond a probe; unsent tail is rejected until actually sent/probed | `contraction_keeps_multiple_publications_ack_authority_and_never_acks_unsent_tail` |
| [x] Unsolicited/invalid replies cannot renew lifetime; silent expiry clears byte ownership for reuse | `contracted_flight_invalid_unsolicited_and_silent_replies_cannot_renew_lifetime` |
| [x] Delayed partial/prefix-completing ACK cannot shorten a capped persist lifetime | `delayed_data_acks_cannot_shorten_capped_persist_silence_deadline` |
| [x] Earlier ordinary loss keeps its retry/backoff budget across persist/reopening and exhausts normally | `contraction_preserves_prior_data_loss_budget_on_reopening` |
| [x] Probe transmit failure, explicit cancellation and exact reset reclaim only the affected stream; reused state and sibling remain usable | `contracted_flight_probe_failure_cancellation_and_reset_release_only_its_owner` |

Targeted execution is retained in [persist-targeted.json](evidence/n1-flight-followup/persist-targeted.json)
and its [transcript](evidence/n1-flight-followup/persist-targeted.txt). Synthetic
scheduler ticks qualify these state transitions, not a real-time network soak.
The unchanged 128-byte send and 256-byte receive payload budgets apply.
Rollback restores ordinary retry exhaustion for contracted outstanding flights.

N1.1/N1.2 remain open for general segmentation/larger flights, simultaneous open,
TIME-WAIT/tuple reuse and ISNs, handshake/active/SYN-loss timing, complete RFC 5681,
general active streams/reliable close and active window/persist behavior, MSS,
urgent processing and the remaining unchecked RFC criteria. Nonzero-shrink
policy and old window-update ordering still need broader qualification. These
are implementation/evidence gaps; no Linux/KVM, physical hardware, independent
reviewer or multi-day dependency blocks this software work.


### Source-context preflight and probe sequence follow-up

Before the locked full run acquired its lock, a read-only preflight rejected the
stale unsafe-review source-context identities. The queued run was interrupted
before executing any suite phase; [its record](evidence/n1-flight-followup/queued-preflight.json)
is separate from a full-test failure/pass. Review of the four changed safe source
files preserves all 718 unsafe construct digests and locations, per-site review
text and obligations. Only source identities/line totals are refreshed in the
inventory and review manifest; [the context record](evidence/n1-flight-followup/source-context-review.json)
states the reviewed ownership, slice bounds and unchanged synchronization boundary.
The check remains mandatory and unmodified.

`duplex_control_sequence_includes_unacknowledged_new_persist_byte_across_wrap`
adds a seventh CONTRACT script: when persist has sent the first new byte without
an ordinary flight, ACK/window/challenge/cancellation SEQ must include that byte
in SND.NXT. Both ordinary and wrapping sequences are checked without retiring
queued bytes. This complements outstanding-prefix contraction coverage.


### Timer-captured retransmission prefix

Review while the full suite was queued found a bug introduced by the aggregate
multi-publication slice: retrying all outstanding bytes at the oldest deadline
could retransmit a younger publication before one RTO had elapsed since its send.
The [queued runner](evidence/n1-flight-followup/queued-timer-review.json) was
interrupted before lock acquisition and before executing a suite phase.

`retry_prefix` now captures only bytes present when a data timer starts or
restarts. Later publications retain cumulative ACK authority but cannot enlarge
that timer's retry range. New ACKs retire the prefix; a normal ACK timer restart
or window reopening captures all remaining outstanding bytes for the new RTO.
After timeout, all already-published bytes may join the next backed-off interval.
No per-packet payload copies or unbounded record allocations are introduced.

| Scoped timer criterion | Production wire regression |
| --- | --- |
| [x] Append one tick before oldest timeout; retry only the older bytes, then allow an aged combined retry after backoff, including sequence wrap | `oldest_timer_cannot_retransmit_a_later_publication_early_across_wrap` |
| [x] Partial ACK restarts the timer; a subsequent late append cannot enter that earlier captured retry | `partial_ack_timer_restart_captures_only_bytes_already_published` |
| [x] Persist ACK drains the captured prefix while younger bytes remain; reopening establishes their timer before retry | `persist_ack_can_retire_retry_prefix_before_younger_bytes_and_reopen_safely` |

The [negative control](evidence/n1-flight-followup/timer-negative-control.txt)
reinstates only full-prefix retransmission in otherwise current source and fails
at the expected one-tick-old-byte assertion. Production source is restored
before positive tests. This is a control for the introduced bug, not a claim
that the original `79916aa` already supported multiple publications.

Positive execution is retained in [timer-targeted.json](evidence/n1-flight-followup/timer-targeted.json)
and the [transcript](evidence/n1-flight-followup/timer-targeted.txt): all 99 transport
and three estimator tests pass, along with strict library Clippy, formatting,
nine unsafe-review checker regressions, inventory/review identity and Markdown
links. The [timer context review](evidence/n1-flight-followup/timer-context-review.json)
retains unchanged 718-site unsafe identities/locations and unchanged obligations.


### Reopening at the persist silence deadline

A second read-only review found a boundary regression in the persist deadline
protection: when a valid ACK simultaneously drained the transmitted prefix and
reopened the peer window, the queued tail could retain the old silence deadline
and expire before publication. The [queued run](evidence/n1-flight-followup/queued-reopening-review.json)
was interrupted before lock acquisition and before a suite phase executed.
The reopening guard now covers any owned queued send, establishing the new timer
before checking old expiry, while retaining byte authority and prior retry history.

`reopening_ack_at_silence_deadline_drains_flight_and_publishes_queued_tail` is the
eighth CONTRACT script. Actual RX arrives at the exact silence deadline; both an
ordinary prefix and the sole newly probed byte drain while reopening. Normal and
wrapping sequences must publish the exact queued tail, establish its timer and
release ownership on cancellation. The [old-guard negative control](evidence/n1-flight-followup/reopen-negative-control.txt)
fails at the expected tail-publication assertion. The reviewed source context is
retained in [reopen-context-review.json](evidence/n1-flight-followup/reopen-context-review.json).

[Reopening targeted results](evidence/n1-flight-followup/reopen-targeted.json) and
the [transcript](evidence/n1-flight-followup/reopen-targeted.txt) retain all 100
passing transport tests, strict library Clippy, formatting, inventory/review
identity and Markdown checks. The previous three estimator tests use unchanged
source and retain their passing execution in the timer transcript above.

### Retained final-slice validation (2026-10-27)

The machine-wide locked `~/.genos-codex/fulltest` completed `cargo xtask test`
with exit 0 on clean source commit
`79714a789bee6fd8969fc7dc15a972906c7f8926`, from 08:59:46 to 10:43:56 UTC.
The [result](evidence/n1-flight-followup/full-result.json),
[raw transcript](evidence/n1-flight-followup/full-test.txt) and
[run/criterion index](evidence/n1-flight-followup/index.json) retain its identity.
All 758 kernel tests passed, including 100 transport cases and the three RTT
estimator tests; the feature-enabled growth-provider tests, 63 shell tests and
136 xtask tests also passed. Both native network variants passed at 37,911 and
36,869 ms within their unchanged 120,000 ms budgets. This is the ARM host's
`genos-q35-tcg-v4` TCG profile, not KVM or physical-device evidence.

All 48 protection groups / 188 CPU-profile cases passed, with
[retained manifests](evidence/n1-flight-followup/serial-protection-manifests.txt).
Normal debug/release/recovery boot, recovery transfer/session, scripting,
pipeline, console-mode, power, console-workflow and all five VirtIO matrix cases
also passed. Their manifests and text logs are retained under `full-artifacts/`
through the index; native packet captures use lossless complete-file hexadecimal
JSON, and serial logs with control bytes/line endings use lossless UTF-8 JSON
strings with original byte hashes. The
[artifact hashes](evidence/n1-flight-followup/artifact-sha256.json) cover retained
files. Both ordinary and `network-test-faults` freestanding x86_64 kernel
Clippy checks passed with warnings denied; see the
[commands/results](evidence/n1-flight-followup/freestanding-clippy.json).

The earlier full attempt on the same clean commit stopped before the upper NMI
guard VM ran: Cargo could not read extracted `smallvec-1.16.4/src/lib.rs` in the
temporary dependency cache although its `.cargo-ok` marker existed. The
[failed build log](evidence/n1-flight-followup/cache-failed-full/build.txt),
[failure manifest](evidence/n1-flight-followup/cache-failed-full/manifest.json)
and full-attempt metadata/transcript remain indexed. No kernel assertion failed
there. The [repair record](evidence/n1-flight-followup/cache-repair.json) lists
152 available pinned archives verified against `Cargo.lock` checksums and
materialized into independent temporary source/cache copies. The unchanged-source
retry above passed the previously unexecuted NMI probe and the complete suite.
No test, budget, quota, dependency version or executable source changed between
these attempts.

N1.1/N1.2 remain **Partial**. General MSS-driven segmentation/larger flights,
simultaneous open, TIME-WAIT/2MSL/tuple reuse and ISNs, handshake/active/SYN-loss
timers, full RFC 5681/fast recovery, general active streams/reliable close,
active window/persist, broader nonzero shrink/update ordering, MSS negotiation,
urgent processing and the unchecked checklist criteria remain software work.
The current slice needs no Linux/KVM, human-review or multi-day-run exception
to explain those gaps. This final evidence update changes documentation only;
the executable source under test is the commit identified above.

## Current host coverage additions (2026-12-27)

These entries supersede earlier gap descriptions only for the named cases.
The [compiled matrix](TCP_TRACEABILITY.md) records remaining unsupported behavior.

| Scope | Production wire tests | Limits |
| --- | --- | --- |
| Active-origin simultaneous open with the original ISS, exact crossed SYN-ACK or final ACK, and sequence-qualified reset | `crossed_syn_keeps_both_sequences_and_accepts_either_completion`, `crossed_syn_reset_failure_cancel_and_exhaustion_release_client`, `compatibility_crossed_open_ignores_wrong_irs` | Empty handshake segments. Early data and FIN during establishment remain unsupported. |
| Local-first accepted streams including crossed FIN, slot reuse, exact FIN re-ACK, reset isolation and tuple reuse after 24,000 ticks | `time_wait_reacks_only_exact_fin_and_blocks_tuple_until_restarted_deadline`, `time_wait_capacity_reserves_before_fin_and_releases_on_abort_or_expiry`, `local_first_close_preserves_receive_half_and_wraps_fin_sequence` | 16 metadata records, no payload. At saturation a local-first close fails before FIN and the coordinator aborts that stream. Peer-first close needs no reservation. Reboot protection and secure ISNs remain unsupported. |
| Async SYN/request RTO, first and subsequent RTT samples, post-loss fallback, ACK stop, passive SYN-ACK loss fallback | `async_syn_and_data_backoff_fallback_karn_and_ack_stop`, `active_clean_handshake_and_request_sample_rtt_in_order`, `passive_syn_ack_loss_transfers_fallback_to_first_data_timer` | Nominal 100 Hz. Passive handshake retains the owner-fairness limit of three 25-tick intervals. Compatibility uses poll counts. No wall-clock claim. |
| Async window contraction, partial ACK, loss, queued and outstanding probes, reopening and cleanup | `active_contraction_preserves_partial_ack_and_bounds_suffix_retry`, `active_persist_caps_rejects_unsent_ack_and_reopens_after_probe_ack`, `active_zero_window_silence_device_failure_and_cancel_reclaim_request` | One outstanding request segment. Only exact receive sequence can update credit. |
| Compatibility request segmentation and window admission | `compatibility_default_mss_and_window_split_large_request_without_unsent_ack`, `compatibility_two_segment_flight_accepts_cumulative_ack_only_inside_credit` | Two segments on clean open within the 1000-byte request cap, default IPv4 MSS 536. Fixed polling budget excludes indefinite responsive persist. |
| SYN-only MSS advertisement, peer MSS segmentation, nonzero window shrink, first loss threshold and retransmission bounds | `syn_mss_limits_passive_publications_retries_and_nonzero_shrink`, `active_syn_advertises_decoder_bound_and_small_offer_caps_retry` | Receive decoder limit 1400 bytes. A zero MSS is conservatively limited to one byte. Passive sends retain the 128-byte queue. No dynamic path MTU or extension negotiation. |
| Accepted-stream fast retransmit, recovery and idle restart | `fast_retransmit_counts_only_duplicate_acks_and_deflates_on_progress`, `idle_restart_and_failed_fast_retransmit_clear_history` | Three exact pure duplicate ACKs with unchanged open window, one fast retry charged to the existing budget, deflation on advancing ACK. Aggregate growth remains once per drained flight. Limited transmit and multiple-loss qualification remain open. |
| Active peer-first LAST-ACK, exact FIN retry, port exclusion and bounded cleanup | `active_close_retries_exact_fin_and_only_exact_ack_releases_tuple`, `compatibility_last_ack_saturation_exhaustion_and_failure_reclaim_records`, `consecutive_blocking_exchanges_settle_each_final_ack_without_a_passive_poll` | Four metadata slots. Any IPv4 receive, including a blocking exchange, settles the exact final ACK; the passive poll retries the FIN. Saturation refuses new active requests. Response delivery precedes final ACK, with no application report of later exhaustion. |
| Async response reassembly and receive window | `active_sparse_response_first_arrival_and_ordered_fin_across_wrap`, `active_sparse_capacity_cancel_and_reuse_clear_all_positions` | A 16-byte bitmap indexes the existing 128-byte response. Compatibility still requires contiguous packets. |
| Freestanding fault-enabled budget gate | `guest_tcp_profile_probe_checks_wrap_credit_and_ordered_fin` | Synthetic crossed SYN, unsent ACK rejection, MSS credit and ordered FIN. Guest run pending with `cargo xtask test-network`. |

All additions are volatile. Reverting the TCP changes restores the former transport behavior without a disk or ABI migration. No guest execution is claimed for these changes.
