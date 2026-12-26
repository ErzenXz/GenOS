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
Audit date: 2026-10-27. The RFC body controls if its Appendix B table differs;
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
| OPTIONS | [net.rs](../kernel/src/net.rs): four bounded option regressions; [network_option_tests.rs](../kernel/src/network_option_tests.rs): production passive/active decoder validation |
| SPARSE | [tcp_reassembly.rs](../kernel/src/tcp_reassembly.rs): five fixed-budget queue regressions; [network_reassembly_tests.rs](../kernel/src/network_reassembly_tests.rs): `sparse_intervals_keep_first_bytes_fin_and_advertised_right_edge_across_wrap`, `singleton_interval_exhaustion_recovers_by_consumption_without_eviction`, `sparse_queue_cancellation_reuse_and_reset_leave_sibling_intact` |
| PERSIST | [network_persist_tests.rs](../kernel/src/network_persist_tests.rs): four responsive/invalid/silent peer, data-probe ACK, wrap, long-RTO, failure and cancellation cases |
| ACTIVE | [network_active_tests.rs](../kernel/src/network_active_tests.rs): twelve wire regressions for reset/ACK/FIN admission, destinations, capacity, corruption and cleanup |
| CONTRACT | [network_persist_tests.rs](../kernel/src/network_persist_tests.rs): eight contraction/probe scripts for wrap, capped responsive probing, delayed ACK, deadline-boundary reopening, retry preservation, failure, cleanup and probe SND.NXT (October 26 matrix) |
| FLIGHT | [network_flight_tests.rs](../kernel/src/network_flight_tests.rs): eight multi-publication window-growth, wrap, ACK/loss/timer, late-publication retry bounds, byte/cwnd and cleanup scripts; aggregate retransmitted prefix, no per-packet RTT records |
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
| [ ] MUST-4 — base option support | P: SYN advertises 1400 bytes and peer MSS limits payloads. See mss in TCP_TRACEABILITY.md. Path and option combinations remain open. |
| [ ] MUST-5 — options on incoming traffic | P: common parser walks options on all packets (OPTIONS); active/passive decoder regressions exist. Negotiated option semantics and full state audit remain open. |
| [x] MUST-6 — unknown options | OPTIONS validates/ignores unknown TLVs and continues to following known options; malformed lengths fail without stream mutation in shared active/passive decoders. |
| [x] MUST-7 — bad option lengths | OPTIONS rejects missing, zero, one, overrunning and wrong MSS lengths; maximum header truncations and valid recovery are retained. |
| [ ] MUST-8 — ISN evolution | G: active/passive ISNs use fixed constants XOR tuple/request fields; implement time-based allocation and reuse/boot cases. |
| [ ] MUST-9 — ISN secrecy | G: no keyed ISN function; prevent predictable tuple-derived ISNs and retain deterministic test vectors without exposing live keys. |
| [ ] MUST-10 — simultaneous establishment | P: both clients handle crossed SYN (see open in TCP_TRACEABILITY.md). Handshake payload handling remains open. |
| [ ] MUST-11 — SYN-RECEIVED history | P: active_handshake retains active origin and exact reset sequence. See crossed_syn_reset_failure_cancel_and_exhaustion_release_client. |
| [ ] MUST-12 — abort visibility | P: passive `Failed` / async `Failed` and VM error readiness exist; RST/CLEAN. Audit coordinator/application reporting for every state and pending request. |
| [ ] MUST-13 — post-close lifetime | P: local-first accepted streams retain 2MSL after closure. See close in TCP_TRACEABILITY.md for duplicate FIN restart and exhaustion tests. General active streams remain open. |
| [ ] MUST-14 — MSS handling | P: SYN advertises 1400 bytes and peer MSS limits payloads. See mss in TCP_TRACEABILITY.md. Path and option combinations remain open. |
| [ ] MUST-15 — absent MSS | P: compatibility_default_mss_and_window_split_large_request_without_unsent_ack covers 536-byte default and smaller windows. IPv6 application TCP absent. |
| [ ] MUST-16 — effective payload bound | P: SYN advertises 1400 bytes and peer MSS limits payloads. See mss in TCP_TRACEABILITY.md. Path and option combinations remain open. |
| [ ] MUST-17 — application Nagle control | G: no socket Nagle setting; define interface, behavior and disable-control regression. |
| [ ] MUST-18 — RTT ambiguity | P: retransmitted passive flights excluded by `handle_stream_segment`; KARN/ACK/FLIGHT/CONTRACT conservatively exclude retransmitted, mixed-publication and probed data. Add SYN/FIN, per-packet multiple-flight and both active-path sampling tests. |
| [ ] MUST-19 — loss/congestion algorithms | P: passive `poll_tcp_passive_stream` backs off and updates cwnd; RETRY/VM. Complete companion checklist below; compatibility polling remains a gap. |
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
| [ ] MUST-34 — peer window contraction | P: WINDOW protects invalid update; ZERO/PERSIST exercise small/closed windows. CONTRACT adds passive zero shrink with one/several outstanding publications, partial/delayed ACKs and reopening. Nonzero shrink, old update ordering and active paths remain open. |
| [ ] MUST-35 — receive zero window | P: actual free storage advertised by `receive_window`; WINDOW/EOF. Add standard probe response while all buffers occupied. |
| [ ] MUST-36 — sender persist | P: PERSIST/CONTRACT emit one owned byte at SND.UNA. ACK authority is the original ordinary transmitted prefix, or just the probed byte when no flight existed; probes supply no RTT/cwnd growth. Async probes now have wire tests under persist in TCP_TRACEABILITY.md. Compatibility remains finite. |
| [ ] MUST-37 — responsive persist lifetime | P: PERSIST/CONTRACT keep passive queued and outstanding sends alive through repeated responsive zero-window ACKs and capped backoff, with explicit cancel/reset/device-failure cleanup; silent/unsolicited/invalid replies cannot buy lifetime. Async probes now have wire tests under persist in TCP_TRACEABILITY.md. Compatibility remains finite. |
| [ ] MUST-38 — send SWS policy | G: small-window sending is not SWS avoidance; implement policy with override/deadline tests. |
| [ ] MUST-39 — receive SWS policy | G: advertises every bounded free-byte change; add receiver threshold policy and progress tests. |
| [ ] MUST-40 — delayed ACK bound | P: passive ACKs immediate in DUP/GAP; no delayed queue. Add tick/time assertions and both active paths before claiming criterion complete. |
| [ ] MUST-41 — passive-open independence | P: OWNER/CLEAN isolate transport slots. Add live listener/connection coexistence and unrelated active-operation admission proof. |
| [ ] MUST-42 — shared-port listening | P: concurrent VM clients and handshake slots exist. Add listener continuing through SYN-SENT/SYN-RECEIVED with distinct four-tuples. |
| [ ] MUST-43 — local bind address | G: no connection local-IP parameter; add optional bind interface and invalid/nonlocal address tests. |
| [ ] MUST-44 — implicit source selection | P: `route_next_hop`, stack `address` drive SYN source. Add multi-address/no-route tests; current DHCP single-address profile is narrower. |
| [ ] MUST-45 — fixed source selection | P: `send_tcp` uses stack address; add per-connection explicit local address continuity tests across address changes. |
| [ ] MUST-46 — active destination validation | P: ACTIVE rejects zero/0-prefix, loopback, multicast/reserved, limited/local directed broadcast and zero port before port allocation or transmit in both active paths. Full route/address-class audit remains open. |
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
| [ ] MUST-59 — queued contiguous processing | P: SPARSE handles arbitrary disjoint intervals within 128 queued payload bytes, ACKs through all contiguous held bytes and defers EOF across gaps/wrap/exhaustion. Async response bitmap and ordered FIN are indexed under ack in TCP_TRACEABILITY.md. Compatibility lacks sparse reassembly. |
| [ ] MUST-60 — unpushed send liveness | P: sends start immediately or persist; ZERO/ACK. Add queued/no-PSH application progress or explicit failure tests on every path. |
| [ ] MUST-61 — final segment PSH | P: `transmit_stream_flight` and active request use PSH; ACK checks retransmitted bytes. Add exact flags on final split segment and all active sends. |
| [ ] MUST-62 — urgent boundary convention | G: pointer absent in parser; add off-by-one, wrap and zero-urgent-pointer vectors. |
| [ ] MUST-63 — source admission | P: `invalid_passive_sources_cannot_reserve_slots_or_provoke_replies` silently rejects zero/0-prefix, loopback, multicast/reserved, limited and local directed-broadcast sources before reservation. Complete IP source policy audit remains open. |
| [x] MUST-64 — option alignment | OPTIONS walks byte-aligned TLVs; unaligned unknown/MSS options and all four NOP alignment offsets parse without aligned memory assumptions. |
| [ ] MUST-65 — outbound MSS placement | P: SYN advertises 1400 bytes and peer MSS limits payloads. See mss in TCP_TRACEABILITY.md. Path and option combinations remain open. |
| [ ] MUST-66 — controls at zero receive space | P: RST checked before passive payload capacity; RST and ZERO separate. Add full-window RST test; urgent handling still absent. |
| [ ] MUST-67 — advertised MSS basis | P: SYN advertises 1400 bytes and peer MSS limits payloads. See mss in TCP_TRACEABILITY.md. Path and option combinations remain open. |
| [ ] MUST-68 — option encoding | P: SYN advertises 1400 bytes and peer MSS limits payloads. See mss in TCP_TRACEABILITY.md. Path and option combinations remain open. |
| [ ] MUST-69 — padding | G: no padded options emitted; add EOL/zero-padding wire oracle and rejection/ignore policy tests. |

## RFC 9293 recommendation identifiers

| Criterion | Status; implementation/evidence; remaining action or declared choice |
| --- | --- |
| [ ] REC-1 | G: window field stored as `u16`; review widened arithmetic in sequence/window calculations and test overflow boundaries. |
| [ ] SHLD-1 | G: fixed XOR ISNs; add keyed generator and retained deterministic vectors. |
| [ ] SHLD-2 | G: incoming RST may include data; RST covers empty segment only. Verify accepted RST discards data without delivery. |
| [ ] SHLD-3 | G: local-first close/data-discard behavior unqualified; add loss-indicating reset and pending-read cleanup cases. |
| [ ] SHLD-4 | C: timestamps absent; no accelerated TIME-WAIT reuse is selected. |
| [ ] SHLD-5 | P: SYN advertises 1400 bytes. IPv6 TCP absent. |
| [ ] SHLD-6 | G: no variable path-MTU adaptation; add reduced MTU/header-boundary tests or explicitly justify fixed-link profile. |
| [ ] SHLD-7 | G: no Nagle coalescing/control; document application latency choice and test small-send behavior. |
| [ ] SHLD-8 | C: ECN negotiation/response absent; valid unnegotiated control bits are not malformed merely because unsupported. |
| [ ] SHLD-9 | G: only terminal failure reporting; add intermediate retry warning. |
| [ ] SHLD-10 | G: no R1 threshold model; specify units/default and compare retained traces. |
| [ ] SHLD-11 | G: bounded R2 policy lacks companion real-time default; add policy and timing evidence. |
| [ ] SHLD-12 | C: no keepalive selected; add zero-payload wire tests if enabled. |
| [ ] SHLD-13 | C: application urgent API absent; do not recommend urgent use when adding mandatory receiver support. |
| [ ] SHLD-14 | P: SPARSE wire tests prove the passive advertised right edge stays fixed across disjoint arrivals, merges and FIN, advancing only on application consumption. Active receive-window accounting remains open. |
| [ ] SHLD-15 | P: ZERO blocks new payload; add nonzero shrink below outstanding flight and distinguish retransmission from new bytes. |
| [ ] SHLD-16 | P: ACK retransmits a suffix; add peer-window contraction while bytes remain outstanding. |
| [ ] SHLD-17 | P: PERSIST/CONTRACT prove responsive passive zero-window exemption with queued and already-transmitted bytes, explicit cancellation and retained prior loss budget; nonzero shrink and active paths remain open. |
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
| [ ] SHLD-29 | P: PERSIST/CONTRACT prove the first passive probe after one current RTO, including long RTO and outstanding-flight contraction. Active paths remain open. |
| [ ] SHLD-30 | P: PERSIST exercises one-second initial probes, doubling through the sixty-second cap and no early probe, including long RTO. Clock saturation and active paths remain open. |
| [ ] SHLD-31 | P: SPARSE holds up to 128 disjoint singleton intervals across a 256-byte window, first-arrival overlap, exhaustion without eviction/reset and exact recovery. Async response maps are bounded to 128 bytes. Compatibility lacks sparse reassembly. |

## RFC 9293 optional identifiers

Optional extensions may be declined; receiving valid unnegotiated traffic still
requires the base protocol's ignore/validation behavior. These decisions do not
waive mandatory rows above.

| Criterion | Declared choice / evidence needed |
| --- | --- |
| MAY-1 | Half-duplex close interface choice not finalized; EOF covers peer-first only. Define local close semantics and data-loss notification. |
| MAY-2 | Early TIME-WAIT reuse declined. |
| MAY-3 | SYN always advertises 1400 bytes. See mss in TCP_TRACEABILITY.md. |
| MAY-4 | Reuse of IPv4 Identification for identical retransmissions is not selected; the encoder advances the datagram ID per publication. FLIGHT repacketizes only its timer-captured outstanding prefix; no identical-datagram ID reuse is claimed. |
| MAY-5 | Keepalive declined; fixed idle lifetime is an application resource policy, not a keepalive feature. |
| MAY-6 | Payload-bearing keepalive declined with keepalive. |
| MAY-7 | Outside-window old-byte retransmission policy unqualified; add contraction scripts before choosing. |
| MAY-8 | Passive responsive persist is selected with fixed per-owner memory and explicit cancellation (PERSIST); silence still expires. Async persist is covered in TCP_TRACEABILITY.md. Compatibility polling is finite. |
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
| [ ] 6298 §2.1 | RTO proves 100-tick initial passive data RTO at nominal 100 Hz. Async SYN uses 100 ticks (see rto in TCP_TRACEABILITY.md). Passive SYN-ACK remains 25 ticks and compatibility polls. |
| [x] 6298 §2.2 — passive data estimator | RTO initializes SRTT=R, RTTVAR=R/2 and RTO=SRTT+max(G,4*RTTVAR); numeric first-sample vector and production wire ACK prove this scoped criterion. |
| [x] 6298 §2.3 — passive data estimator | RTO updates RTTVAR using old SRTT before the 1/8 SRTT update. Independent numeric vectors and three successive wire ACK samples cover order/rounding. |
| [x] 6298 §2.4–2.5 — passive data estimator | RTO tests one-second floor, sixty-second cap, u64 sample extremes and capped backoff; other TCP paths are not covered. |
| [ ] 6298 §3 | KARN and ACK prove passive retransmitted-flight ambiguity exclusion; qualify per-RTT sampling and active paths. |
| [x] 6298 §4 — passive data estimator | RTO uses max(one tick,4*RTTVAR) and conservative fractional rounding; zero RTT/low variance/rounding tests retained. |
| [ ] 6298 §5.1–5.4 | ACK/RETRY cover one-flight timer and prefix restart; FLIGHT adds multiple publications, stop-on-final-ACK, no-early-retry including late appended bytes, ACK timer recapture and wrap tests within 128 bytes. General per-segment timing/active paths remain open. |
| [ ] 6298 §5.5–5.6 | RTO proves effective passive data backoff and cap, no early retry, exhaustion, cleanup and recovery after a fresh sample. SYN and both active paths remain open. |
| [ ] 6298 §5.7 | Async and passive lost-SYN fallback scripts are indexed under rto. Compatibility and real-time proof remain open. |
| [ ] 5681 §3.1 | Passive cwnd/ssthresh counters exercised by VM/ACK; FLIGHT adds bounded multi-publication admission with a numeric cwnd oracle; no independent complete FlightSize/growth oracle. Add slow start, congestion avoidance, per-new-byte ACK growth and timeout cases. |
| [ ] 5681 §3.2 | Bounded fast retransmit and deflation on progress (see congestion in TCP_TRACEABILITY.md). Limited transmit and multiple losses remain open. |
| [ ] 5681 §4.1 | idle_restart_and_failed_fast_retransmit_clear_history covers a passive restart after one RTO. Broader idle schedules remain open. |
| [ ] 5681 §4.2 | Immediate passive ACKs exist; add in-order/gap/gap-fill, loss/duplication and real-time ACK timing cases. |
| [ ] 5681 §4.3 | General multiple-loss recovery absent; add loss in consecutive flights and partial cumulative ACK progression. |

## Active-client profile and non-Appendix close-out criteria

| Criterion | Current implementation/evidence; remaining acceptance case |
| --- | --- |
| [ ] Active asynchronous request/response | ACTIVE now covers independent connect/data/FIN admission, checksum corruption, wrong ACK/sequence, response capacity, exhaustion and transmit failure. Async window, persist and timing evidence is indexed in TCP_TRACEABILITY.md. General streaming and reliable FIN completion remain open. |
| [ ] Compatibility exchange | ACTIVE proves contiguous FIN admission and explicit response-overflow failure before ACKing discarded bytes; caller must discard the response buffer on `None`. General segmentation, window handling, timers and reliable local close remain open. |
| [ ] Active reset authority | ACTIVE proves SYN-ACK reset authority and synchronized exact/in/out-of-window resets for async; compatibility ignores guessed resets and accepts exact sequence only. Broader compatibility reset generation/challenge policy and complete all-state reset proof remain open. |
| [ ] Active close authority | ACTIVE proves missing-gap FIN cannot advance or complete either active path. Both return after sending FIN. Background LAST-ACK is indexed under close in TCP_TRACEABILITY.md. Final error notification remains open. |
| [ ] General application streams | Passive repeated 128-byte operations and VM 1024-byte exchange exist; active paths are bounded transactions. Add arbitrary-length repeated send/read interface, backpressure and exact byte totals across every segmentation. |
| [ ] Multiple segments in flight | FLIGHT publishes additional queued bytes during window growth before earlier ACKs within the existing 128-byte queue, sharing one timer/retry history and repacketizing its outstanding prefix on timeout. Wrap, cumulative/partial ACK, loss, saturation and cleanup pass. General MSS-driven segmentation, larger flights and fast recovery remain open. |
| [ ] Arbitrary receive intervals | SPARSE implements multiple disjoint intervals without eviction and stable advertised right-edge accounting in passive streams; 128 queued payload positions plus 128 delivery bytes. Active general receive intervals remain open. |
| [ ] Simultaneous/local-first half-close | CLOSE adds local-first receive after FIN ACK, unread bytes/window, sequence wrap, crossed FIN, bad/duplicate ACKs, exhaustion/cancellation/device failure. Add complete all-close-state reset coverage and TIME-WAIT; simultaneous open remains separate. |
| [ ] Sequence-space lifetime | WRAP/ACK/FLIGHT prove bounded cumulative arithmetic across multiple publications. Add delayed old incarnation segments, port/tuple reuse, ISN reboot policy and retained TIME-WAIT records under exhaustion. |
| [ ] Resource cleanup | CLEAN/OWNER/CANCEL prove slot lifecycle at transport/socket queue layers. Extend same failure/cancel/timeout assertions to every new flight, reassembly interval, TIME-WAIT record and estimator; verify siblings remain usable. |

Valid unsupported SACK, timestamps, window scaling, ECN and source-routing
features are separate from malformed length/checksum data. Urgent support,
MSS and complete lifetime handling are mandatory gaps rather than optional
extension choices. Hardware and wall-clock soak are not prerequisites for these
pure state-machine implementation/tests; no external dependency currently
explains the open software criteria.

To re-audit identifier inventory, compare distinct table identifiers here against
the RFC Appendix B: MUST-1 through MUST-69, SHLD-1 through SHLD-31,
MAY-1 through MAY-18 and REC-1 (119 distinct IDs). Retain source regression names
when adding run evidence; never infer an active-path pass from a passive test.
