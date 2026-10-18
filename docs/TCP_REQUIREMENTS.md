# Bounded passive TCP requirement-to-test matrix

N1.1 and N1.2 remain **Partial** under the [roadmap status language](../ROADMAP.md#status-language).
This matrix tracks the declared IPv4 accepted-stream profile in
[Networking](NETWORKING.md), not every requirement in RFC 9293 Appendix B.
An exhaustive requirement-ID audit, including active-open and compatibility
clients, remains open. A profile limitation does not waive a mandatory TCP rule
or establish RFC conformance.

The profile has four global passive handshake slots and four stream slots,
with a two-slot per-process-incarnation ceiling. Each stream has a 128-byte
send queue, one outstanding segment, a 128-byte delivery buffer and one
128-byte deferred receive segment. Receive storage is at most 256 bytes;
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
unless identified otherwise. The host wire suite passes locally (20 tests, including four new partial-ACK
regressions). Clean-tree full-suite evidence is recorded below.

| Requirement / reference | Code owner in [network.rs](../kernel/src/network.rs) | Positive and negative regression cases | Scope and remaining criteria |
| --- | --- | --- | --- |
| Header bounds, checksum and tuple admission: 9293 §3.1, §3.10.7 | `decode_passive_segment`, `pump_passive_rx`; `net::parse_tcp` | `checksum_corruption_and_foreign_tuple_never_change_stream_state` feeds every frame truncation, a corrupted checksum and a foreign port; valid packet delivery in `duplicates_are_acknowledged_without_duplicate_delivery` | Bounded IPv4 admission. TCP option semantics and reserved/control-bit combinations need a complete audit; passing framing checks does not validate options. |
| Passive SYN/ACK admission: 9293 §3.5, §3.10.7 | `start_tcp_passive`, `handle_handshake_segment` | `net::tests::passive_tcp_handshake_requires_exact_bounded_packets` checks valid SYN/final ACK and wrong sequence; QEMU `USER_SOCKET_PASSIVE_LISTEN_READY` through accepted-child markers exercises real handshake | Full SYN-RECEIVED retransmit/reset and early-data fault matrix remains open. Active open is a separate bounded transaction. |
| Cumulative sequence and ACK arithmetic: 9293 §3.4, §3.10.7.4; timer restart: 6298 §5.3 | `sequence_in_window`, `handle_stream_segment` | `sequence_wrap_preserves_order_and_exact_send_completion`; `forged_ack_cannot_change_peer_window_or_complete_send`; new `partial_ack_retransmits_only_suffix_across_wrap_and_wire_faults` and `partial_ack_cannot_ack_unsent_bytes_or_postpone_with_duplicates` | New slice retires only an acknowledged prefix within the outstanding flight and retransmits its suffix; duplicate/old ACKs do not restart its timer and ACKs cannot consume queued unsent bytes. Multiple outbound flights remain open. |
| Ordered reassembly and duplicate suppression: 9293 §3.8, §3.10.7.4 | `handle_stream_segment`, `consume_tcp_passive_stream_receive` | `duplicates_are_acknowledged_without_duplicate_delivery`; `deferred_data_and_fin_wait_until_every_gap_closes`; `overlap_cannot_deliver_conflicting_deferred_bytes` | One deferred segment; gaps cannot reach the application or advance ACK beyond contiguous bytes. Partial overlap is declined with first bytes retained. Arbitrary overlap trimming/merging and additional reorder slots remain open. |
| Receive window accounting and FIN admission: 9293 §3.8.6, §3.10.7.4 | `receive_window`, `send_stream_ack`, `handle_stream_segment` | `full_receive_window_reopens_after_consumption_without_losing_bytes`; `fin_waits_for_an_open_receive_window` | Advertise actual bounded free storage, including zero. Dynamic windows, broad window-shrink/update ordering and delayed-window-update cases remain open. |
| Peer zero window / persist: 9293 §3.8.6.1 | `poll_tcp_passive_stream`, `transmit_stream_flight` | `zero_window_defers_payload_and_reopening_resumes_exact_bytes`; `zero_window_persists_with_bounded_probes_and_releases_its_slot` | No queued payload flight at zero window; bounded probes and small-window sends preserve bytes. Persist expiry releases the slot without congestion loss. The fixed idle expiry is a profile deviation from indefinite responsive-peer persistence; general persist behavior remains open. |
| Half-close and orderly FIN sequencing: 9293 §3.6, §3.6.1, §3.10.7.4 | `handle_stream_segment`, `start_tcp_passive_stream_close`, `poll_tcp_passive_stream` | `deferred_data_and_fin_wait_until_every_gap_closes`; `no_data_or_second_fin_is_admitted_after_peer_eof`; QEMU concurrent clients half-close, receive guest FIN and require EOF | Peer-first half-close is exercised. Full simultaneous open/close, local-first half-close, TIME-WAIT/2MSL and delayed duplicate FIN matrix remain open. |
| Reset validation and isolation: 9293 §3.5.2–3.5.3, §3.10.7.4 | `handle_stream_segment`, `cancel_tcp_passive_stream` | `reset_requires_exact_receive_sequence_and_challenges_in_window_guess`; `cancellation_and_reset_leave_sibling_stream_usable` | Exact receive-sequence RST is accepted, in-window guess challenged, old RST ignored. Challenge ACK is bounded per tick. Broad reset generation/all-state tests and independent rate-policy evaluation remain open. |
| RTT sampling, retransmission and exhaustion: 9293 §3.8.1, §3.10.8; 6298 §2–§5 | `handle_stream_segment`, `poll_tcp_passive_stream` | `retransmitted_ack_does_not_supply_an_ambiguous_rtt_sample`; `slow_reader_does_not_stop_outbound_retransmissions`; new `partial_ack_preserves_retry_budget_and_cleans_up` | Bounded adaptive RTO/backoff; Karn exclusion and original-flight retry history survive partial ACKs. SRTT/RTTVAR, RFC timer units/minima, full estimator and longer loss/delay matrix remain open. |
| Congestion response: 9293 §3.8.2; 5681 §3.1–§3.2 | `handle_stream_segment`, `poll_tcp_passive_stream` | QEMU sustained first-response loss checks `NETWORK_REGRESSION_BUDGET_OK` congestion counters; new partial-ACK tests check one growth event per completed original flight | Bounded cwnd/ssthresh response exists. One outstanding segment prevents general flight behavior; duplicate-ACK fast retransmit/recovery and complete RFC 5681 validation remain open. |
| Abort/cancellation, timeout and resource ownership: 9293 §3.9.1, §3.10.5, §3.10.8; local engineering contract | `cancel_tcp_passive_stream`, `poll_tcp_passive_stream`, `start_tcp_passive_stream` | `stream_capacity_exhaustion_is_bounded_and_reusable`; `cancellation_and_reset_leave_sibling_stream_usable`; new `partial_ack_cancellation_and_transmit_failure_release_slots` and `partial_ack_preserves_retry_budget_and_cleans_up` | Slot cleanup and sibling isolation are bounded invariants. Transport host tests do not independently prove the process incarnation/capability boundary; retain ABI/process and QEMU tests as well. |

## Valid unsupported traffic versus malformed input

Bad TCP data offsets, truncations and checksum failures are malformed and are
dropped before stream mutation. A checksum-valid foreign tuple has no authority
over an existing stream. Valid traffic that exceeds a fixed receive/window or
reorder budget is a capacity/profile case, not inherently malformed TCP.
Segments larger than the 128-byte delivery buffer currently reset the stream;
other declined window/gap cases receive the current cumulative ACK for retry.
The oversized-segment reset, declining overlapping reassembly, expiring persist
and the bounded RTT policy remain interoperability gaps.

SACK, timestamps, window scaling, ECN, urgent-data semantics, path-MTU adaptation
and general TCP option processing are outside the declared implementation
evidence. Optional negotiated extensions must be distinguished from mandatory
base behavior during the remaining RFC Appendix B audit. Simultaneous open,
TIME-WAIT and a full RFC 6298 estimator are missing behaviors, not malformed-peer
cases. IPv6 application streams and the active client need separate matrices.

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
