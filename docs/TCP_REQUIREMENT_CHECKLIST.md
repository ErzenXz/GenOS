# TCP requirement-ID checklist

This is the N1.1 audit index, read together with the [bounded evidence matrix](TCP_REQUIREMENTS.md)
and [network contract](NETWORKING.md). It inventories every distinct RFC 9293
Appendix B identifier against the current IPv4 passive, asynchronous active and
compatibility active implementations. **Partial**: an indexed requirement is not
an implemented requirement. No general TCP conformance is claimed.

Normative criteria are the individually labelled sentences in
[RFC 9293](https://www.rfc-editor.org/rfc/rfc9293.html#appendix-B), with
[RFC 6298](https://www.rfc-editor.org/rfc/rfc6298.html) and
[RFC 5681](https://www.rfc-editor.org/rfc/rfc5681.html) companions below.
Audit date: 2026-10-20. The RFC body controls if its Appendix B table differs;
for example, MAY-5 and SHLD-25 retain their body keyword rather than the table's
column placement. Repeated identifiers (including MUST-20, MUST-46, MUST-56,
MUST-57, SHLD-5 and MUST-15) include every applicable case, rather than being
counted as additional requirements. IP source routing is conditional on the
lower-layer feature; its absence is distinct from implemented source routing.

Status cells: **P** means a bounded implementation and named source regression
exist but the full criterion remains open; **G** means missing behavior or missing
criterion-specific proof; **C** means conditional behavior is currently disabled
or unavailable. A code-only observation is not a passing test. All unchecked rows
remain work, except optional choices explicitly recorded as declined. This index
records test source, not a fresh execution result; successful run/commit evidence
belongs in the parent matrix. Changes to any indexed implementation require this
index to be reviewed again.

## Code and retained test references

Implementation references below resolve to [network.rs](../kernel/src/network.rs)
(`NetworkStack` methods), [net.rs](../kernel/src/net.rs) (wire parser), and the
[transport harness](../kernel/src/network_transport_tests.rs), which compiles the
production state machines. Short evidence keys expand to retained source tests:

| Key | Test source and exact test name |
| --- | --- |
| CHECK | [network_tests.rs](../kernel/src/network_tests.rs): `checksum_corruption_and_foreign_tuple_never_change_stream_state` |
| DUP | Same file: `duplicates_are_acknowledged_without_duplicate_delivery` |
| GAP | Same file: `deferred_data_and_fin_wait_until_every_gap_closes` |
| OVERLAP | Same file: `overlap_cannot_deliver_conflicting_deferred_bytes` |
| WRAP | Same file: `sequence_wrap_preserves_order_and_exact_send_completion` |
| ACK | Same file: `partial_ack_retransmits_only_suffix_across_wrap_and_wire_faults`, `partial_ack_cannot_ack_unsent_bytes_or_postpone_with_duplicates` |
| WINDOW | Same file: `forged_ack_cannot_change_peer_window_or_complete_send`, `full_receive_window_reopens_after_consumption_without_losing_bytes` |
| ZERO | Same file: `zero_window_defers_payload_and_reopening_resumes_exact_bytes`, `zero_window_persists_with_bounded_probes_and_releases_its_slot` |
| RST | Same file: `reset_requires_exact_receive_sequence_and_challenges_in_window_guess` |
| EOF | Same file: `no_data_or_second_fin_is_admitted_after_peer_eof`, `fin_waits_for_an_open_receive_window` |
| KARN | Same file: `retransmitted_ack_does_not_supply_an_ambiguous_rtt_sample` |
| RETRY | Same file: `slow_reader_does_not_stop_outbound_retransmissions`, `partial_ack_preserves_retry_budget_and_cleans_up` |
| CLEAN | Same file: `cancellation_and_reset_leave_sibling_stream_usable`, `partial_ack_cancellation_and_transmit_failure_release_slots`, `stream_capacity_exhaustion_is_bounded_and_reusable` |
| SYN | [net.rs](../kernel/src/net.rs): `passive_tcp_handshake_requires_exact_bounded_packets` |
| OWNER | [network_fairness_tests.rs](../kernel/src/network_fairness_tests.rs): `owner_limits_combine_handshakes_streams_and_distinguish_incarnations`, `handshake_exhaustion_and_establishment_transfer_preserve_owner_budget` |
| SYNRETRY | Same file: `duplicate_syn_flood_cannot_extend_retries_or_block_another_owner` |
| CANCEL | [network_schedule_tests.rs](../kernel/src/network_schedule_tests.rs): `seeded_udp_active_tcp_and_accepted_cancellation_recovery_fails_again` |
| MERGE | [network_reassembly_tests.rs](../kernel/src/network_reassembly_tests.rs): all five overlap/prefix/FIN/capacity regressions, including wrap and cleanup |
| RTO | [tcp_timing.rs](../kernel/src/tcp_timing.rs): three numeric tests; [network_timing_tests.rs](../kernel/src/network_timing_tests.rs): three passive wire timer regressions |
| CLOSE | [network_close_tests.rs](../kernel/src/network_close_tests.rs): five local-first/simultaneous-close, FIN-window/timer, exhaustion and cleanup regressions |
| VM | [network contract verification](NETWORKING.md#verification): deterministic VirtIO TCP markers and concurrent host clients; exact completed-run evidence remains in [TCP matrix](TCP_REQUIREMENTS.md#reproduction-and-retained-cases) |

Each row below identifies a criterion by its authoritative ID. The review action
is local implementation/test work; short labels are locators, not replacements
for the normative source. “Both active paths” means `tcp_exchange` and
`start_tcp_async` / `poll_tcp_async`; neither inherits passive regression evidence.

## RFC 9293 mandatory identifiers

| Criterion | Status; current implementation/evidence; remaining action |
| --- | --- |
| [ ] MUST-1 — window representation | P: `TcpPacket.window` is `u16`; WINDOW/ZERO exercise bounded values. Add high-bit/all-ones windows to both active paths and passive admission. |
| [ ] MUST-2 — transmitted checksum | P: `send_tcp_with_window` generates transport checksum; ACK/CHECK/VM use generated packets. Add independent checksum oracle over odd/even payload and options on every path. |
| [ ] MUST-3 — received checksum | P: `decode_passive_segment`, `decode_tcp_reply`; CHECK covers passive. Add both active-path corruption/truncation and nonmutation cases. |
| [ ] MUST-4 — base option support | G: `parse_tcp` skips the header extension; implement and test EOL/NOP/MSS semantics. |
| [ ] MUST-5 — options on incoming traffic | G: parser offsets past options but does not interpret them; exercise every state and legal placement. |
| [ ] MUST-6 — unknown options | G: skipped header bytes do not establish a validated option walk; add valid unknown-option continuation and malformed-length distinction. |
| [ ] MUST-7 — bad option lengths | G: only overall data offset is checked; add bounded option walker and malformed length cases. |
| [ ] MUST-8 — ISN evolution | G: active/passive ISNs use fixed constants XOR tuple/request fields; implement time-based allocation and reuse/boot cases. |
| [ ] MUST-9 — ISN secrecy | G: no keyed ISN function; prevent predictable tuple-derived ISNs and retain deterministic test vectors without exposing live keys. |
| [ ] MUST-10 — simultaneous establishment | G: passive and active handshakes are separate transaction types; implement SYN-SENT receiving SYN and retained crossed-handshake scripts. |
| [ ] MUST-11 — SYN-RECEIVED history | G: `PassiveTcpOperation` only represents passive origin; add active-origin history/reset transitions. |
| [ ] MUST-12 — abort visibility | P: passive `Failed` / async `Failed` and VM error readiness exist; RST/CLEAN. Audit coordinator/application reporting for every state and pending request. |
| [ ] MUST-13 — post-close lifetime | G: `finish_tcp_passive_stream` releases slot; no TIME-WAIT table. Implement 2MSL, duplicate FIN restart and tuple reuse rejection. |
| [ ] MUST-14 — MSS handling | G: fixed 128-byte passive payload budget and header without MSS are not negotiation; implement sender/receiver MSS options. |
| [ ] MUST-15 — absent MSS | G: active transaction request can exceed the IPv4 default in `tcp_exchange`; add default-aware segmentation. IPv6 application TCP absent. |
| [ ] MUST-16 — effective payload bound | G: fixed local buffer/MSS constants do not combine peer MSS with path/header budgets; add calculation and boundary tests. |
| [ ] MUST-17 — application Nagle control | G: no socket Nagle setting; define interface, behavior and disable-control regression. |
| [ ] MUST-18 — RTT ambiguity | P: retransmitted passive flights excluded by `handle_stream_segment`; KARN/ACK. Add SYN/FIN, multiple-flight and both active-path sampling tests. |
| [ ] MUST-19 — loss/congestion algorithms | P: passive `poll_tcp_passive_stream` backs off and updates cwnd; RETRY/VM. Complete companion checklist below; fixed active retry interval remains a gap. |
| [ ] MUST-20 — connection failure thresholds | P: RETRY/SYNRETRY prove hard cleanup budget. No lower-layer negative advice/R1 mechanism; implement and test R1/R2 distinctions for data and SYN. |
| [ ] MUST-21 — user failure policy | G: hardcoded retry constants; expose per-connection R2 setting with authority/range tests. |
| [ ] MUST-22 — handshake failure policy | P: `poll_tcp_passive` and active paths have bounded retries; SYNRETRY. Unify threshold semantics with data and test all origins. |
| [ ] MUST-23 — handshake timeout duration | G: fixed 25-tick deadlines / three attempts lack the required real-time duration; define ticks-to-time policy and test minimum SYN failure period. |
| [ ] MUST-24 — optional keepalive control | C: no keepalive implementation; if enabled, add per-connection opt-in interface and tests. Idle resource expiry is not keepalive. |
| [ ] MUST-25 — keepalive default | C: keepalive absent; retain default-off test if introduced. |
| [ ] MUST-26 — keepalive eligibility | C: add idle/no-outstanding-data guards and negative tests before enabling keepalive. |
| [ ] MUST-27 — keepalive interval control | C: add bounded configuration interface before enabling keepalive. |
| [ ] MUST-28 — keepalive timing default | C: add real-time default/override tests before enabling keepalive. |
| [ ] MUST-29 — keepalive loss tolerance | C: add repeated-probe/lost-ACK behavior before enabling keepalive. |
| [ ] MUST-30 — urgent processing | G: `TcpPacket` omits urgent pointer; implement wire/state handling and application contract. |
| [ ] MUST-31 — urgent extent | G: add urgent extent tracking across buffer boundaries, wrap and repeated reads. |
| [ ] MUST-32 — urgent notification | G: no urgent event/readiness path; add exact-owner asynchronous notification. |
| [ ] MUST-33 — urgent status query | G: no application query; implement extent/status and stale-authority tests. |
| [ ] MUST-34 — peer window contraction | P: WINDOW protects invalid update; ZERO exercises small/closed windows. Add valid shrink below outstanding flight, old updates and reopening while partial ACKs arrive. |
| [ ] MUST-35 — receive zero window | P: actual free storage advertised by `receive_window`; WINDOW/EOF. Add standard probe response while all buffers occupied. |
| [ ] MUST-36 — sender persist | P: `poll_tcp_passive_stream` probes; ZERO. Add actual data-probe semantics and both active paths. |
| [ ] MUST-37 — responsive persist lifetime | G: ZERO currently proves fixed idle expiry. Add responsive-peer zero-window survival plus explicit application resource-management cancellation; avoid timer-only abort. |
| [ ] MUST-38 — send SWS policy | G: small-window sending is not SWS avoidance; implement policy with override/deadline tests. |
| [ ] MUST-39 — receive SWS policy | G: advertises every bounded free-byte change; add receiver threshold policy and progress tests. |
| [ ] MUST-40 — delayed ACK bound | P: passive ACKs immediate in DUP/GAP; no delayed queue. Add tick/time assertions and both active paths before claiming criterion complete. |
| [ ] MUST-41 — passive-open independence | P: OWNER/CLEAN isolate transport slots. Add live listener/connection coexistence and unrelated active-operation admission proof. |
| [ ] MUST-42 — shared-port listening | P: concurrent VM clients and handshake slots exist. Add listener continuing through SYN-SENT/SYN-RECEIVED with distinct four-tuples. |
| [ ] MUST-43 — local bind address | G: no connection local-IP parameter; add optional bind interface and invalid/nonlocal address tests. |
| [ ] MUST-44 — implicit source selection | P: `route_next_hop`, stack `address` drive SYN source. Add multi-address/no-route tests; current DHCP single-address profile is narrower. |
| [ ] MUST-45 — fixed source selection | P: `send_tcp` uses stack address; add per-connection explicit local address continuity tests across address changes. |
| [ ] MUST-46 — active destination validation | G: async rejects only zero address/port at this layer; add broadcast/multicast/invalid address rejection in both active paths without sending packets. |
| [ ] MUST-47 — soft error delivery | G: terminal Failed readiness exists, but ICMP/urgent/excess-retry soft reports do not; add per-connection reason/subreason interface and negative isolation tests. |
| [ ] MUST-48 — DSCP interface | G: `send_ipv4_from` leaves field zero; add application configuration and wire propagation tests. |
| [ ] MUST-49 — TTL configuration | G: `send_ipv4_from` hardcodes 64; add validated policy and wire tests. |
| [ ] MUST-50 — unfamiliar IP options | G: IPv4 IHL skips options; add valid unknown-option packets with corrected checksums and preserved TCP delivery. |
| [ ] MUST-51 — source route request | C: IP source-routing service and ABI absent. Declare lower-layer policy; if enabled implement active route request/validation. |
| [ ] MUST-52 — route precedence | C: before enabling source routing, test application route winning over received route. |
| [ ] MUST-53 — reverse route | C: before enabling source routing, retain reverse route and test every outgoing segment. |
| [ ] MUST-54 — ICMP demultiplexing | G: TCP paths decode TCP only; add validated quoted tuple/sequence routing and foreign/truncated quote tests. |
| [ ] MUST-55 — obsolete ICMP handling | G: ignored implicitly, without retained criterion test; add Source Quench nonmutation case to every TCP path. |
| [ ] MUST-56 — soft ICMP non-abort | G: no ICMP TCP dispatch/tests; add all soft-error classes and verify continued connection plus application report. |
| [ ] MUST-57 — destination admission | P: passive decoder checks exact local address; CHECK covers foreign port only. Add broadcast/multicast SYN/segments and prove silent drop on every receive entry. |
| [ ] MUST-58 — cumulative acknowledgment | P: DUP/GAP/ACK/WRAP cover passive cumulative semantics. MERGE adds passive overlap/FIN/wrap cases. Add independent both-active regressions. |
| [ ] MUST-59 — queued contiguous processing | P: GAP promotes one held segment when contiguous. Add multiple held intervals/FIN and prove ACK reflects all contiguous queued bytes. |
| [ ] MUST-60 — unpushed send liveness | P: sends start immediately or persist; ZERO/ACK. Add queued/no-PSH application progress or explicit failure tests on every path. |
| [ ] MUST-61 — final segment PSH | P: `transmit_stream_flight` and active request use PSH; ACK checks retransmitted bytes. Add exact flags on final split segment and all active sends. |
| [ ] MUST-62 — urgent boundary convention | G: pointer absent in parser; add off-by-one, wrap and zero-urgent-pointer vectors. |
| [ ] MUST-63 — source admission | G: exact existing tuples do not validate new SYN source; add invalid/broadcast/multicast/zero source SYN tests and reject before reservation/response. |
| [ ] MUST-64 — option alignment | G: no option walker; add MSS/unknown options at every byte alignment after NOP. |
| [ ] MUST-65 — outbound MSS placement | G: no MSS emitted currently; before enabling MSS prove absent on all non-SYN and retransmit paths. |
| [ ] MUST-66 — controls at zero receive space | P: RST checked before passive payload capacity; RST and ZERO separate. Add full-window RST test; urgent handling still absent. |
| [ ] MUST-67 — advertised MSS basis | G: no advertised MSS; implement receive-path-derived value independent of variable options, with boundary tests. |
| [ ] MUST-68 — option encoding | G: no option encoder; add exact lengths plus malformed incoming options. |
| [ ] MUST-69 — padding | G: no padded options emitted; add EOL/zero-padding wire oracle and rejection/ignore policy tests. |

## RFC 9293 recommendation identifiers

| Criterion | Status; implementation/evidence; remaining action or declared choice |
| --- | --- |
| [ ] REC-1 | G: window field stored as `u16`; review widened arithmetic in sequence/window calculations and test overflow boundaries. |
| [ ] SHLD-1 | G: fixed XOR ISNs; add keyed generator and retained deterministic vectors. |
| [ ] SHLD-2 | G: incoming RST may include data; RST covers empty segment only. Verify accepted RST discards data without delivery. |
| [ ] SHLD-3 | G: local-first close/data-discard behavior unqualified; add loss-indicating reset and pending-read cleanup cases. |
| [ ] SHLD-4 | C: timestamps absent; no accelerated TIME-WAIT reuse is selected. |
| [ ] SHLD-5 | G: add nondefault IPv4 MSS advertisement; IPv6 TCP absent. |
| [ ] SHLD-6 | G: no variable path-MTU adaptation; add reduced MTU/header-boundary tests or explicitly justify fixed-link profile. |
| [ ] SHLD-7 | G: no Nagle coalescing/control; document application latency choice and test small-send behavior. |
| [ ] SHLD-8 | C: ECN negotiation/response absent; valid unnegotiated control bits are not malformed merely because unsupported. |
| [ ] SHLD-9 | G: only terminal failure reporting; add intermediate retry warning. |
| [ ] SHLD-10 | G: no R1 threshold model; specify units/default and compare retained traces. |
| [ ] SHLD-11 | G: bounded R2 policy lacks companion real-time default; add policy and timing evidence. |
| [ ] SHLD-12 | C: no keepalive selected; add zero-payload wire tests if enabled. |
| [ ] SHLD-13 | C: application urgent API absent; do not recommend urgent use when adding mandatory receiver support. |
| [ ] SHLD-14 | P: WINDOW tests storage accounting. Prove advertised right edge never retreats as queued bytes/FIN move between buffers. |
| [ ] SHLD-15 | P: ZERO blocks new payload; add nonzero shrink below outstanding flight and distinguish retransmission from new bytes. |
| [ ] SHLD-16 | P: ACK retransmits a suffix; add peer-window contraction while bytes remain outstanding. |
| [ ] SHLD-17 | G: idle/retry expiry may kill shrunken-window streams; add responsive peer exemption and application cancellation policy. |
| [ ] SHLD-18 | G: immediate ACK strategy selected; retain reason for bounded profile and measured cost before adopting delay. |
| [ ] SHLD-19 | P: immediate ACKs satisfy more frequent acknowledgment; add independent wire-count/timing checks for full-sized trains. |
| [ ] SHLD-20 | G: no soft-report API to disable; define bounded opt-out behavior alongside MUST-47. |
| [ ] SHLD-21 | G: no mutable per-connection DSCP setting. |
| [ ] SHLD-22 | G: no DSCP propagation from application; add exact bits on data/ACK/retry. |
| [ ] SHLD-23 | C: application cannot change DSCP; preserve stable-per-connection default if interface added. |
| [ ] SHLD-24 | C: IP source route absent; specify latest validated route update behavior if enabled. |
| [ ] SHLD-25 | G: no soft ICMP application reporting; add correct connection and reason evidence. |
| [ ] SHLD-26 | G: no hard ICMP dispatch; document synchronized-state policy and test spoofed quotes. |
| [ ] SHLD-27 | G: no general send coalescing; test PSH behavior when queued sends combine. |
| [ ] SHLD-28 | P: fixed flight uses available local bytes/window; add general segmentation and full-sized train tests. |
| [ ] SHLD-29 | P: ZERO checks bounded probe schedule; add measured RTO-to-first-probe relation and active paths. |
| [ ] SHLD-30 | P: ZERO exercises exponential probe schedule; add time-unit/cap/overflow assertions. |
| [ ] SHLD-31 | P: GAP/OVERLAP retain one reorder segment; add interval trimming/merging and exhaustion without stream reset. |

## RFC 9293 optional identifiers

Optional extensions may be declined; receiving valid unnegotiated traffic still
requires the base protocol's ignore/validation behavior. These decisions do not
waive mandatory rows above.

| Criterion | Declared choice / evidence needed |
| --- | --- |
| MAY-1 | Half-duplex close interface choice not finalized; EOF covers peer-first only. Define local close semantics and data-loss notification. |
| MAY-2 | Early TIME-WAIT reuse declined; implement ordinary TIME-WAIT first. |
| MAY-3 | Always advertising MSS not yet selected; MSS encoder absent. |
| MAY-4 | Retransmission repacketization not implemented; ACK retains suffix within one original flight. |
| MAY-5 | Keepalive declined; fixed idle lifetime is an application resource policy, not a keepalive feature. |
| MAY-6 | Payload-bearing keepalive declined with keepalive. |
| MAY-7 | Outside-window old-byte retransmission policy unqualified; add contraction scripts before choosing. |
| MAY-8 | Indefinite receive-window closure needs explicit application resource policy; ZERO proves bounded storage only. |
| MAY-9 | Received DSCP exposure declined; API absent. |
| MAY-10 | IP timestamp option generation declined; unknown-option handling still needs MUST-50 proof. |
| MAY-11 | IP record-route option generation declined; unknown-option handling still needs MUST-50 proof. |
| MAY-12 | Passive ACK/RST hardening partially present (ACK/RST); active paths need sequence-aware reset validation. |
| MAY-13 | Immediate duplicate ACK chosen for gaps (GAP/DUP); add ACK rate/work bound under flood. |
| MAY-14 | FLUSH operation declined; abort/cancel exists (CLEAN/CANCEL). |
| MAY-15 | Application PSH control declined; test mandatory sender liveness/final PSH instead. |
| MAY-16 | Send aggregation not general; retain queued byte ownership and exhaustion proof when introduced. |
| MAY-17 | Received PSH notification declined; reads must remain byte-stream operations. |
| MAY-18 | Alternative congestion algorithm not selected; bounded cwnd counters are not a validated alternative. |

## Companion algorithm checklist

| Criterion | Current evidence; remaining acceptance case |
| --- | --- |
| [ ] 6298 §2.1 | RTO proves 100-tick initial passive data RTO at nominal 100 Hz. SYN and active paths retain 25-tick initial timers and remain open. |
| [x] 6298 §2.2 — passive data estimator | RTO initializes SRTT=R, RTTVAR=R/2 and RTO=SRTT+max(G,4*RTTVAR); numeric first-sample vector and production wire ACK prove this scoped criterion. |
| [x] 6298 §2.3 — passive data estimator | RTO updates RTTVAR using old SRTT before the 1/8 SRTT update. Independent numeric vectors and three successive wire ACK samples cover order/rounding. |
| [x] 6298 §2.4–2.5 — passive data estimator | RTO tests one-second floor, sixty-second cap, u64 sample extremes and capped backoff; other TCP paths are not covered. |
| [ ] 6298 §3 | KARN and ACK prove passive retransmitted-flight ambiguity exclusion; qualify per-RTT sampling and active paths. |
| [x] 6298 §4 — passive data estimator | RTO uses max(one tick,4*RTTVAR) and conservative fractional rounding; zero RTT/low variance/rounding tests retained. |
| [ ] 6298 §5.1–5.4 | ACK/RETRY cover one-flight timer and prefix restart; add multiple flights, stop-on-final-ACK, no-early-retry and wrap tests. |
| [ ] 6298 §5.5–5.6 | RTO proves effective passive data backoff and cap, no early retry, exhaustion, cleanup and recovery after a fresh sample. SYN and both active paths remain open. |
| [ ] 6298 §5.7 | Fixed SYN/data timers do not encode fallback; add lost-SYN transition and post-handshake real-time RTO proof. |
| [ ] 5681 §3.1 | Passive cwnd/ssthresh counters exercised by VM/ACK; no multiple-flight admission or independent FlightSize numeric oracle. Add slow start, congestion avoidance, per-new-byte ACK growth and timeout cases. |
| [ ] 5681 §3.2 | No duplicate-ACK fast retransmit/recovery. Add three-duplicate-ACK, limited duplicate definition, partial recovery and reordered ACK scripts. |
| [ ] 5681 §4.1 | No idle-window restart qualification; add idle greater than RTO with no data in flight and bounded restart flight. |
| [ ] 5681 §4.2 | Immediate passive ACKs exist; add in-order/gap/gap-fill, loss/duplication and real-time ACK timing cases. |
| [ ] 5681 §4.3 | General multiple-loss recovery absent; add loss in consecutive flights and partial cumulative ACK progression. |

## Active-client profile and non-Appendix close-out criteria

| Criterion | Current implementation/evidence; remaining acceptance case |
| --- | --- |
| [ ] Active asynchronous request/response | `start_tcp_async` / `poll_tcp_async` bound request/response to 128 bytes and one shared operation. VM proves ordinary success/refusal/cancellation; CANCEL proves cancel/restart/late-reply isolation. Add independent scripted connect/data/FIN states with checksum corruption, wrong ACK, wrong sequence, window zero/shrink, exhaustion and transmit failure. |
| [ ] Compatibility exchange | `tcp_exchange` bounds request to 1000 bytes and response to caller capacity; VM proves HTTP/refusal only. It advances remote sequence by full incoming payload even when response copy truncates; add explicit truncation/failure contract and no-silent-loss regression. |
| [ ] Active reset authority | Both active paths fail on any matching-tuple RST before sequence validation. Add SYN ACK validation and synchronized RST exact/in-window/out-of-window scripts. Passive RST tests do not cover this. |
| [ ] Active close authority | Compatibility exchange increments/ACKs FIN without first enforcing contiguous FIN sequence. Async requires current sequence but completes immediately after sending FIN. Add missing-gap FIN, duplicate FIN, local FIN ACK, retransmission and TIME-WAIT proof. |
| [ ] General application streams | Passive repeated 128-byte operations and VM 1024-byte exchange exist; active paths are bounded transactions. Add arbitrary-length repeated send/read interface, backpressure and exact byte totals across every segmentation. |
| [ ] Multiple segments in flight | Passive send state retains a single outstanding segment; cwnd does not authorize parallel outstanding segments. Add bounded flight records, cumulative/partial ACK retirement, loss recovery, queue saturation and reclamation. |
| [ ] Arbitrary receive intervals | MERGE proves prefix trimming, first-arrival contiguous union, deferred FIN, wrap and 256-byte large-segment admission. One deferred 128-byte interval remains: implement multiple disjoint intervals without eviction, and stable advertised right-edge accounting. |
| [ ] Simultaneous/local-first half-close | CLOSE adds local-first receive after FIN ACK, unread bytes/window, sequence wrap, crossed FIN, bad/duplicate ACKs, exhaustion/cancellation/device failure. Add complete all-close-state reset coverage and TIME-WAIT; simultaneous open remains separate. |
| [ ] Sequence-space lifetime | WRAP/ACK prove one-flight arithmetic. Add delayed old incarnation segments, port/tuple reuse, ISN reboot policy and retained TIME-WAIT records under exhaustion. |
| [ ] Resource cleanup | CLEAN/OWNER/CANCEL prove slot lifecycle at transport/socket queue layers. Extend same failure/cancel/timeout assertions to every new flight, reassembly interval, TIME-WAIT record and estimator; verify siblings remain usable. |

Valid unsupported SACK, timestamps, window scaling, ECN and source-routing
features are separate from malformed length/checksum data. Urgent support,
simultaneous open, MSS and TIME-WAIT are mandatory gaps rather than optional
extension choices. Hardware and wall-clock soak are not prerequisites for these
pure state-machine implementation/tests; no external dependency currently
explains the open software criteria.

To re-audit identifier inventory, compare distinct table identifiers here against
the RFC Appendix B: MUST-1 through MUST-69, SHLD-1 through SHLD-31,
MAY-1 through MAY-18 and REC-1 (119 distinct IDs). Retain source regression names
when adding run evidence; never infer an active-path pass from a passive test.
