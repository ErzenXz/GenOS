use super::*;

const OWNER: SocketOwner = SocketOwner {
    slot: 0,
    incarnation: 1,
};
fn owner_for_slot(slot: usize) -> SocketOwner {
    SocketOwner {
        slot: (slot / PASSIVE_TCP_PER_OWNER_BUDGET) as u8,
        incarnation: 1,
    }
}

pub(super) fn peer(port: u16) -> TcpServerPeer {
    TcpServerPeer {
        target: u32::from_be_bytes([10, 0, 0, 2]),
        remote_port: port,
        local_port: 18081,
        source_mac: [2, 0, 0, 0, 0, 2],
        remote_sequence: 1000,
        local_sequence: 5000,
    }
}

fn stack() -> NetworkStack {
    let mut stack = NetworkStack::new();
    stack.available = true;
    stack.address = [10, 0, 0, 1];
    stack
}

fn connected() -> (NetworkStack, TcpServerPeer) {
    let mut stack = stack();
    let peer = peer(40000);
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
    (stack, peer)
}

#[allow(clippy::too_many_arguments)]
fn packet(
    stack: &mut NetworkStack,
    peer: TcpServerPeer,
    seq: u32,
    ack: u32,
    flags: u8,
    window: u16,
    payload: &[u8],
    tick: u64,
) {
    let frame = wire_frame(stack, peer, seq, ack, flags, window, payload);
    stack.device.incoming.push_back(frame);
    stack.pump_passive_rx(tick);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn wire_frame(
    stack: &NetworkStack,
    peer: TcpServerPeer,
    seq: u32,
    ack: u32,
    flags: u8,
    window: u16,
    payload: &[u8],
) -> std::vec::Vec<u8> {
    let mut sender = self::stack();
    sender.address = peer.target.to_be_bytes();
    sender
        .send_tcp_with_window(
            stack.device.mac(),
            stack.address,
            peer.remote_port,
            peer.local_port,
            seq,
            ack,
            flags,
            payload,
            window,
        )
        .unwrap();
    sender.device.outgoing.pop().unwrap()
}

fn op(stack: &NetworkStack) -> PassiveTcpStreamOperation {
    stack.passive_streams[0].unwrap()
}

fn last_tcp(stack: &NetworkStack) -> net::TcpPacket<'_> {
    let ip = parse_ipv4_frame(stack.device.outgoing.last().unwrap()).unwrap();
    assert!(net::transport_checksum_valid(
        ip.source,
        ip.destination,
        6,
        ip.payload
    ));
    parse_tcp(ip.payload).unwrap()
}

#[test]
fn duplicates_are_acknowledged_without_duplicate_delivery() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, b"hello", 1);
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, b"hello", 2);
    assert_eq!(op(&stack).receive_len, 5);
    assert!(op(&stack).deferred.is_empty());
    assert_eq!(last_tcp(&stack).acknowledgment, 1005);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert_eq!(op(&stack).receive_len, 0);
}

#[test]
fn deferred_data_and_fin_wait_until_every_gap_closes() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1010, 5000, 0x19, 256, b"third", 1);
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, b"first", 2);
    assert_eq!(op(&stack).remote_sequence, 1005);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert_eq!(op(&stack).receive_len, 0, "a gap cannot reach Ring 3");
    assert!(!op(&stack).peer_fin);
    packet(&mut stack, peer, 1005, 5000, 0x18, 256, b"2nd!!", 3);
    assert_eq!(op(&stack).remote_sequence, 1016);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert_eq!(&op(&stack).receive[..5], b"third");
    assert!(op(&stack).peer_fin);
}

#[test]
fn reset_requires_exact_receive_sequence_and_challenges_in_window_guess() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 999, 0, 0x04, 0, &[], 1);
    assert!(!op(&stack).reset, "old reset must not kill a connection");
    let sent = stack.device.outgoing.len();
    packet(&mut stack, peer, 1001, 0, 0x04, 0, &[], 2);
    assert!(!op(&stack).reset);
    assert_eq!(stack.device.outgoing.len(), sent + 1);
    assert_eq!(last_tcp(&stack).flags, 0x10);
    packet(&mut stack, peer, 1000, 0, 0x04, 0, &[], 3);
    assert!(
        matches!(stack.poll_tcp_passive_stream(3), PassiveTcpStreamProgress::Reset(p) if p == peer)
    );
}

#[test]
fn forged_ack_cannot_change_peer_window_or_complete_send() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x10, 64, &[], 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"hello", 2));
    packet(&mut stack, peer, 1000, 99999, 0x10, 0, &[], 3);
    assert_eq!(op(&stack).peer_window, 64);
    assert_eq!(op(&stack).send_len, 5);
    packet(&mut stack, peer, 99999, 5005, 0x10, 0, &[], 4);
    assert_eq!(op(&stack).send_len, 5, "out-of-window ACK has no authority");
}

#[test]
fn zero_window_defers_payload_and_reopening_resumes_exact_bytes() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], 1);
    let sent = stack.device.outgoing.len();
    assert!(stack.start_tcp_passive_stream_send(peer, b"hello", 2));
    assert_eq!(
        stack.device.outgoing.len(),
        sent,
        "zero window forbids payload flight"
    );
    packet(&mut stack, peer, 1000, 5000, 0x10, 3, &[], 3);
    stack.poll_tcp_passive_stream(3);
    assert_eq!(last_tcp(&stack).payload, b"hel");
    packet(&mut stack, peer, 1000, 5003, 0x10, 3, &[], 4);
    stack.poll_tcp_passive_stream(4);
    assert_eq!(last_tcp(&stack).payload, b"lo");
    packet(&mut stack, peer, 1000, 5005, 0x10, 3, &[], 5);
    assert!(
        matches!(stack.poll_tcp_passive_stream(5), PassiveTcpStreamProgress::SendComplete(p) if p == peer)
    );
}

#[test]
fn retransmitted_ack_does_not_supply_an_ambiguous_rtt_sample() {
    let (mut stack, peer) = connected();
    assert!(stack.start_tcp_passive_stream_send(peer, b"hello", 1));
    let deadline = op(&stack).deadline;
    stack.poll_tcp_passive_stream(deadline);
    let backed_off = op(&stack).rto_ticks;
    packet(&mut stack, peer, 1000, 5005, 0x10, 256, &[], deadline + 1);
    assert_eq!(op(&stack).rto_ticks, backed_off);
}

#[test]
fn full_receive_window_reopens_after_consumption_without_losing_bytes() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, &[b'a'; 128], 1);
    packet(&mut stack, peer, 1128, 5000, 0x18, 256, &[b'b'; 128], 2);
    assert_eq!(last_tcp(&stack).window, 0);
    packet(&mut stack, peer, 1256, 5000, 0x18, 256, b"retry", 3);
    assert_eq!(op(&stack).remote_sequence, 1256);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert_eq!(last_tcp(&stack).window, 128);
    assert_eq!(&op(&stack).receive[..128], &[b'b'; 128]);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    packet(&mut stack, peer, 1256, 5000, 0x18, 256, b"retry", 4);
    assert_eq!(&op(&stack).receive[..5], b"retry");
}

#[test]
fn slow_reader_does_not_stop_outbound_retransmissions() {
    let (mut stack, peer) = connected();
    assert!(stack.start_tcp_passive_stream_send(peer, b"reply", 1));
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, b"unread", 2);
    let transmissions = stack.device.outgoing.len();
    stack.poll_tcp_passive_stream(op(&stack).deadline);
    assert_eq!(stack.device.outgoing.len(), transmissions + 1);
    assert_eq!(last_tcp(&stack).payload, b"reply");
}

#[test]
fn cancellation_and_reset_leave_sibling_stream_usable() {
    let (mut stack, first) = connected();
    let second = peer(40001);
    assert!(stack.start_tcp_passive_stream(second, EarlyStreamData::empty(), OWNER, 0));
    assert!(stack.start_tcp_passive_stream_send(first, b"cancel", 1));
    stack.cancel_tcp_passive_stream(first);
    assert_eq!(last_tcp(&stack).flags, 0x14);
    packet(&mut stack, first, 1000, 5006, 0x10, 256, &[], 2);
    assert!(stack.stream_slot(first).is_none());
    packet(&mut stack, second, 1000, 5000, 0x18, 256, b"healthy", 3);
    assert!(
        matches!(stack.poll_tcp_passive_stream(3), PassiveTcpStreamProgress::Received { peer, len: 7, .. } if peer == second)
    );
}

#[test]
fn zero_window_persists_with_bounded_probes_and_releases_its_slot() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"pending", 2));
    for tick in 3..202 {
        stack.poll_tcp_passive_stream(tick);
    }
    assert!(stack.device.outgoing.len() <= 3);
    assert_eq!(last_tcp(&stack).sequence, 5000);
    assert_eq!(last_tcp(&stack).payload, b"p");
    assert_eq!(op(&stack).send_len, 7);
    assert_eq!(stack.tcp_congestion_events, 0);
    assert!(
        matches!(stack.poll_tcp_passive_stream(202), PassiveTcpStreamProgress::Failed(p) if p == peer)
    );
    assert!(stack.stream_slot(peer).is_none());
}

#[test]
fn sequence_wrap_preserves_order_and_exact_send_completion() {
    let mut stack = stack();
    let mut peer = peer(40000);
    peer.remote_sequence = u32::MAX - 2;
    peer.local_sequence = u32::MAX - 1;
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
    packet(
        &mut stack,
        peer,
        u32::MAX - 2,
        u32::MAX - 1,
        0x18,
        256,
        b"wrap",
        1,
    );
    assert_eq!(op(&stack).remote_sequence, 1);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert!(stack.start_tcp_passive_stream_send(peer, b"wrap", 2));
    packet(&mut stack, peer, 1, 2, 0x10, 256, &[], 3);
    assert!(matches!(
        stack.poll_tcp_passive_stream(3),
        PassiveTcpStreamProgress::SendComplete(_)
    ));
}

#[test]
fn overlap_cannot_deliver_conflicting_deferred_bytes() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1005, 5000, 0x18, 256, b"first", 1);
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, b"0123456789", 2);
    // The missing prefix progresses immediately; the first accepted bytes
    // win the overlap instead of the conflicting retransmitted suffix.
    assert_eq!(op(&stack).remote_sequence, 1010);
    assert_eq!(&op(&stack).receive[..5], b"01234");
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, b"01234", 3);
    assert_eq!(op(&stack).remote_sequence, 1010);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert_eq!(&op(&stack).receive[..5], b"first");
}

#[test]
fn no_data_or_second_fin_is_admitted_after_peer_eof() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x11, 256, &[], 1);
    packet(&mut stack, peer, 1001, 5000, 0x19, 256, b"invalid", 2);
    assert_eq!(op(&stack).remote_sequence, 1001);
    assert_eq!(op(&stack).receive_len, 0);
}

#[test]
fn fin_waits_for_an_open_receive_window() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, &[0; 128], 1);
    packet(&mut stack, peer, 1128, 5000, 0x18, 256, &[1; 128], 2);
    packet(&mut stack, peer, 1256, 5000, 0x11, 256, &[], 3);
    assert!(!op(&stack).peer_fin);
    assert_eq!(op(&stack).remote_sequence, 1256);
    stack.consume_tcp_passive_stream_receive(peer);
    packet(&mut stack, peer, 1256, 5000, 0x11, 256, &[], 4);
    assert!(op(&stack).peer_fin);
}

#[test]
fn stream_capacity_exhaustion_is_bounded_and_reusable() {
    let mut stack = stack();
    for offset in 0..PASSIVE_TCP_STREAM_SLOTS {
        assert!(stack.start_tcp_passive_stream(
            peer(40000 + offset as u16),
            EarlyStreamData::empty(),
            owner_for_slot(offset),
            0
        ));
    }
    assert!(!stack.start_tcp_passive_stream(
        peer(50000),
        EarlyStreamData::empty(),
        SocketOwner { slot: 9, ..OWNER },
        0
    ));
    stack.cancel_tcp_passive_stream(peer(40002));
    assert!(stack.start_tcp_passive_stream(
        peer(50000),
        EarlyStreamData::empty(),
        owner_for_slot(2),
        1
    ));
}

#[test]
fn checksum_corruption_and_foreign_tuple_never_change_stream_state() {
    let (mut stack, peer) = connected();
    let mut sender = self::stack();
    sender.address = peer.target.to_be_bytes();
    sender
        .send_tcp_with_window(
            stack.device.mac(),
            stack.address,
            peer.remote_port,
            peer.local_port,
            1000,
            5000,
            0x18,
            b"safe",
            256,
        )
        .unwrap();
    let frame = sender.device.outgoing.pop().unwrap();
    for length in 0..frame.len() {
        stack.device.incoming.push_back(frame[..length].to_vec());
        stack.pump_passive_rx(1);
        assert_eq!(op(&stack).remote_sequence, 1000);
    }
    let mut corrupt = frame;
    *corrupt.last_mut().unwrap() ^= 1;
    stack.device.incoming.push_back(corrupt);
    stack.pump_passive_rx(2);
    let mut foreign = peer;
    foreign.remote_port += 1;
    packet(&mut stack, foreign, 1000, 5000, 0x18, 256, b"wrong", 3);
    assert_eq!(op(&stack).receive_len, 0);
}

#[test]
fn partial_ack_retransmits_only_suffix_across_wrap_and_wire_faults() {
    // Retained regression scripts: seed selects normal or wrapping SND.UNA.
    // Delay ACK 1 behind ACK 3, duplicate ACK 3, corrupt the full ACK, lose
    // the valid full ACK, then recover through suffix-only retransmission.
    for (seed, initial) in [(0x9293_0001_u32, 5000_u32), (0x9293_0002, u32::MAX - 1)] {
        let mut stack = stack();
        let mut peer = peer(40000);
        peer.local_sequence = initial;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 1));
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(3),
            0x10,
            256,
            &[],
            2,
        );
        assert_eq!(
            op(&stack).local_sequence,
            initial.wrapping_add(3),
            "seed={seed:#x}"
        );
        assert_eq!(op(&stack).send_flight, 3, "seed={seed:#x}");
        assert_eq!(&op(&stack).send[..3], b"def");
        assert!(op(&stack).send[3..].iter().all(|byte| *byte == 0));
        assert!(!stack.consume_tcp_passive_stream_send(peer));
        assert!(!stack.start_tcp_passive_stream_send(peer, b"overwrite", 3));
        assert!(!stack.start_tcp_passive_stream_close(peer, 3));
        let deadline = op(&stack).deadline;
        for (ack, tick) in [(initial.wrapping_add(1), 3), (initial.wrapping_add(3), 4)] {
            packet(&mut stack, peer, 1000, ack, 0x10, 256, &[], tick);
            assert_eq!(op(&stack).deadline, deadline);
        }
        let mut corrupt = wire_frame(&stack, peer, 1000, initial.wrapping_add(6), 0x10, 256, &[]);
        corrupt[14 + 20 + 8] ^= 1; // ACK field, covered by TCP checksum.
        stack.device.incoming.push_back(corrupt);
        stack.pump_passive_rx(5);
        assert_eq!(op(&stack).send_flight, 3);
        let sent = stack.device.outgoing.len();
        stack.poll_tcp_passive_stream(deadline - 1);
        assert_eq!(stack.device.outgoing.len(), sent);
        stack.poll_tcp_passive_stream(deadline);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(3));
        assert_eq!(last_tcp(&stack).payload, b"def");
        let backed_off = op(&stack).rto_ticks;
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(6),
            0x10,
            256,
            &[],
            deadline + 1,
        );
        assert_eq!(op(&stack).rto_ticks, backed_off, "Karn: seed={seed:#x}");
        assert_eq!(op(&stack).stream_sent_bytes, 6);
        assert!(matches!(
            stack.poll_tcp_passive_stream(deadline + 1),
            PassiveTcpStreamProgress::SendComplete(_)
        ));
        assert!(stack.consume_tcp_passive_stream_send(peer));
        assert!(!stack.consume_tcp_passive_stream_send(peer));
        stack.cancel_tcp_passive_stream(peer);
        assert!(stack.passive_streams.iter().all(Option::is_none));
    }
}

#[test]
fn partial_ack_cannot_ack_unsent_bytes_or_postpone_with_duplicates() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x10, 3, &[], 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 2));
    assert_eq!(last_tcp(&stack).payload, b"abc");
    let initial_deadline = op(&stack).deadline;
    // Inside queued bytes, but beyond SND.NXT: no authority to retire data
    // or install the forged zero window. Out-of-window SEQ is inert too.
    for (seq, ack) in [(1000, 5004), (1000, 4999), (999, 5001), (1256, 5001)] {
        packet(&mut stack, peer, seq, ack, 0x10, 0, &[], 3);
        assert_eq!(op(&stack).send_len, 6);
        assert_eq!(op(&stack).peer_window, 3);
        assert_eq!(op(&stack).deadline, initial_deadline);
    }
    let cwnd = op(&stack).congestion_window;
    packet(&mut stack, peer, 1000, 5001, 0x10, 0, &[], 4);
    assert_eq!(op(&stack).peer_window, 0);
    assert_eq!(op(&stack).send_flight, 2);
    assert_eq!(&op(&stack).send[..5], b"bcdef");
    assert_eq!(op(&stack).persist_deadline, 4 + op(&stack).rto_ticks);
    assert_eq!(op(&stack).deadline, 4 + PASSIVE_TCP_STREAM_IDLE_TICKS);
    assert_eq!(op(&stack).congestion_window, cwnd);
    assert_eq!(op(&stack).attempts, 1);
    assert_eq!(op(&stack).sent_at, 2);
    // Reopening resumes the ordinary timer; another duplicate cannot restart it.
    packet(&mut stack, peer, 1000, 5001, 0x10, 3, &[], 5);
    assert_eq!(op(&stack).peer_window, 3);
    let deadline = 5 + op(&stack).rto_ticks;
    assert_eq!(op(&stack).deadline, deadline);
    packet(&mut stack, peer, 1000, 5001, 0x10, 3, &[], 5);
    assert_eq!(op(&stack).deadline, deadline);
    packet(&mut stack, peer, 1000, 5003, 0x10, 3, &[], 6);
    assert!(!op(&stack).send_completed);
    assert_eq!(op(&stack).stream_sent_bytes, 3);
    assert_eq!(&op(&stack).send[..3], b"def");
    assert_eq!(op(&stack).congestion_window, cwnd + PASSIVE_TCP_MSS);
    assert_eq!(op(&stack).rto_ticks, kernel::tcp_timing::MIN_RTO_TICKS);
    stack.poll_tcp_passive_stream(6);
    assert_eq!(last_tcp(&stack).sequence, 5003);
    assert_eq!(last_tcp(&stack).payload, b"def");
    packet(&mut stack, peer, 1000, 5006, 0x10, 3, &[], 7);
    assert_eq!(op(&stack).stream_sent_bytes, 6);
    assert!(stack.consume_tcp_passive_stream_send(peer));
}

#[test]
fn partial_ack_preserves_retry_budget_and_cleans_up() {
    let (mut stack, first) = connected();
    let second = peer(40001);
    assert!(stack.start_tcp_passive_stream(second, EarlyStreamData::empty(), OWNER, 0));
    assert!(stack.start_tcp_passive_stream_send(first, b"abcdef", 1));
    let mut sibling_sequence = 1000;
    let mut next_activity = 100;
    for attempt in 1..RETRIES {
        let deadline = op(&stack).deadline;
        while next_activity < deadline {
            packet(
                &mut stack,
                second,
                sibling_sequence,
                5000,
                0x18,
                256,
                b"s",
                next_activity,
            );
            sibling_sequence += 1;
            assert!(stack.consume_tcp_passive_stream_receive(second));
            next_activity += 100;
        }
        stack.poll_tcp_passive_stream(deadline);
        let backed_off = op(&stack).rto_ticks;
        packet(
            &mut stack,
            first,
            1000,
            5000 + attempt as u32,
            0x10,
            256,
            &[],
            deadline + 1,
        );
        assert_eq!(op(&stack).attempts, attempt + 1);
        assert_eq!(op(&stack).rto_ticks, backed_off);
        assert!(!op(&stack).send_completed);
    }
    let deadline = op(&stack).deadline;
    while next_activity < deadline {
        packet(
            &mut stack,
            second,
            sibling_sequence,
            5000,
            0x18,
            256,
            b"s",
            next_activity,
        );
        sibling_sequence += 1;
        assert!(stack.consume_tcp_passive_stream_receive(second));
        next_activity += 100;
    }
    assert!(
        matches!(stack.poll_tcp_passive_stream(deadline), PassiveTcpStreamProgress::Failed(p) if p == first)
    );
    assert!(stack.stream_slot(first).is_none());
    assert!(stack.stream_slot(second).is_some());
    assert!(stack.start_tcp_passive_stream(first, EarlyStreamData::empty(), OWNER, deadline + 1));
    let index = stack.stream_slot(first).unwrap();
    let reused = stack.passive_streams[index].unwrap();
    assert_eq!(reused.send_len, 0);
    assert_eq!(reused.send_flight, 0);
    assert!(reused.send.iter().all(|byte| *byte == 0));
}

#[test]
fn partial_ack_cancellation_and_transmit_failure_release_slots() {
    for termination in 0..3 {
        let (mut stack, peer) = connected();
        assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 1));
        packet(&mut stack, peer, 1000, 5002, 0x10, 256, &[], 2);
        if termination == 0 {
            stack.device.fail_transmit = true;
            assert!(matches!(
                stack.poll_tcp_passive_stream(op(&stack).deadline),
                PassiveTcpStreamProgress::Failed(_)
            ));
        } else if termination == 1 {
            stack.cancel_tcp_passive_stream(peer);
            packet(&mut stack, peer, 1000, 5006, 0x10, 256, &[], 3);
        } else {
            packet(&mut stack, peer, 1000, 0, 0x04, 0, &[], 3);
            assert!(matches!(
                stack.poll_tcp_passive_stream(3),
                PassiveTcpStreamProgress::Reset(_)
            ));
        }
        assert!(stack.passive_streams.iter().all(Option::is_none));
        stack.device.fail_transmit = false;
        for offset in 0..PASSIVE_TCP_STREAM_SLOTS {
            assert!(stack.start_tcp_passive_stream(
                self::peer(41000 + offset as u16),
                EarlyStreamData::empty(),
                owner_for_slot(offset),
                4
            ));
        }
        assert!(!stack.start_tcp_passive_stream(
            self::peer(50000),
            EarlyStreamData::empty(),
            SocketOwner { slot: 9, ..OWNER },
            4
        ));
        for offset in 0..PASSIVE_TCP_STREAM_SLOTS {
            stack.cancel_tcp_passive_stream(self::peer(41000 + offset as u16));
        }
        assert!(stack.passive_streams.iter().all(Option::is_none));
    }
}

#[path = "network_fairness_tests.rs"]
mod fairness;

#[path = "network_flight_tests.rs"]
mod flights;

#[path = "network_owner_schedule_tests.rs"]
mod owner_schedule;

#[path = "network_reassembly_tests.rs"]
mod reassembly;

fn icmp_reply(
    stack: &NetworkStack,
    source: [u8; 4],
    destination: [u8; 4],
    packet: &[u8],
) -> std::vec::Vec<u8> {
    let mut sender = self::stack();
    sender.address = source;
    assert!(sender.send_ipv4(stack.device.mac(), destination, 1, packet));
    sender.device.outgoing.pop().unwrap()
}

fn echo_packet(operation: AsyncIcmpOperation) -> std::vec::Vec<u8> {
    let mut packet = std::vec![0; 8 + operation.request_len];
    packet[4..8].copy_from_slice(&operation.tag.to_be_bytes());
    packet[8..].copy_from_slice(&operation.request[..operation.request_len]);
    fix_echo_checksum(&mut packet);
    packet
}

fn fix_echo_checksum(packet: &mut [u8]) {
    packet[2..4].fill(0);
    let checksum = net::checksum(packet);
    packet[2..4].copy_from_slice(&checksum.to_be_bytes());
}

fn resolving_echo() -> NetworkStack {
    let mut stack = stack();
    stack.subnet = [255, 255, 255, 0];
    assert!(stack.start_icmp_async([10, 0, 0, 2], b"echo", 0));
    assert!(matches!(
        stack.poll_icmp_async(0),
        AsyncUdpProgress::Pending
    ));
    let mut arp = std::vec![0; 42];
    arp[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
    arp[14..22].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
    arp[22..28].copy_from_slice(&[2, 0, 0, 0, 0, 2]);
    arp[28..32].copy_from_slice(&[10, 0, 0, 2]);
    arp[38..42].copy_from_slice(&stack.address);
    stack.device.incoming.push_back(arp);
    assert!(matches!(
        stack.poll_icmp_async(1),
        AsyncUdpProgress::Pending
    ));
    assert!(matches!(
        stack.async_icmp.unwrap().phase,
        AsyncUdpPhase::Response { .. }
    ));
    let ip = parse_ipv4_frame(stack.device.outgoing.last().unwrap()).unwrap();
    assert_eq!(ip.protocol, 1);
    assert_eq!(ip.payload[0], 8);
    assert_eq!(net::checksum(ip.payload), 0);
    stack
}

#[test]
fn icmp_echo_requires_exact_wire_identity_and_payload() {
    let mut stack = resolving_echo();
    let operation = stack.async_icmp.unwrap();
    let valid = echo_packet(operation);
    for field in [0, 1, 2, 4, 7, 8, 11] {
        let mut packet = valid.clone();
        packet[field] ^= 1;
        if field != 2 {
            fix_echo_checksum(&mut packet);
        }
        let frame = icmp_reply(&stack, operation.target, stack.address, &packet);
        stack.device.incoming.push_back(frame);
        assert!(matches!(
            stack.poll_icmp_async(2),
            AsyncUdpProgress::Pending
        ));
        assert_eq!(stack.async_icmp.unwrap().deadline, operation.deadline);
        assert!(stack.rx.owner == PacketOwner::Free);
    }
    for len in 0..valid.len() {
        let frame = icmp_reply(&stack, operation.target, stack.address, &valid[..len]);
        stack.device.incoming.push_back(frame);
        assert!(matches!(
            stack.poll_icmp_async(2),
            AsyncUdpProgress::Pending
        ));
    }
    for (source, destination) in [
        ([10, 0, 0, 3], stack.address),
        (operation.target, [10, 0, 0, 3]),
    ] {
        let frame = icmp_reply(&stack, source, destination, &valid);
        stack.device.incoming.push_back(frame);
        assert!(matches!(
            stack.poll_icmp_async(2),
            AsyncUdpProgress::Pending
        ));
    }
    let mut oversized = valid.clone();
    oversized.push(0);
    fix_echo_checksum(&mut oversized);
    let frame = icmp_reply(&stack, operation.target, stack.address, &oversized);
    stack.device.incoming.push_back(frame);
    assert!(matches!(
        stack.poll_icmp_async(2),
        AsyncUdpProgress::Pending
    ));
    let frame = icmp_reply(&stack, operation.target, stack.address, &valid);
    stack.device.incoming.push_back(frame);
    match stack.poll_icmp_async(3) {
        AsyncUdpProgress::Complete { bytes, len } => assert_eq!(&bytes[..len], b"echo"),
        _ => panic!("exact echo must complete"),
    }
    assert!(stack.async_icmp.is_none());
    assert!(matches!(stack.poll_icmp_async(4), AsyncUdpProgress::Idle));
}

#[test]
fn icmp_echo_budgets_timeouts_and_failed_transmits_release_slot() {
    let mut stack = stack();
    for target in [[0; 4], [255; 4], [224, 0, 0, 1]] {
        assert!(!stack.start_icmp_async(target, b"echo", 0));
    }
    assert!(!stack.start_icmp_async([10, 0, 0, 2], b"", 0));
    assert!(!stack.start_icmp_async([10, 0, 0, 2], &[0; 129], 0));
    assert_eq!(stack.next_icmp_tag, 1);
    assert!(stack.start_icmp_async([10, 0, 0, 2], &[7; 128], 0));
    assert!(!stack.start_icmp_async([10, 0, 0, 3], b"other", 0));
    assert!(!stack.start_udp_async([10, 0, 0, 2], 53, b"query", 0));
    assert!(!stack.start_tcp_async([10, 0, 0, 2], 80, b"query", 0));
    for tick in [0, 25, 50] {
        assert!(matches!(
            stack.poll_icmp_async(tick),
            AsyncUdpProgress::Pending
        ));
    }
    assert_eq!(stack.device.outgoing.len(), 3);
    assert!(matches!(
        stack.poll_icmp_async(75),
        AsyncUdpProgress::Failed
    ));
    assert!(stack.async_icmp.is_none());
    assert!(stack.start_udp_async([10, 0, 0, 2], 53, b"query", 76));
    assert!(!stack.start_icmp_async([10, 0, 0, 2], b"echo", 76));
    stack.cancel_socket_async();
    assert!(stack.start_icmp_async([10, 0, 0, 2], b"echo", 77));
    stack.device.fail_transmit = true;
    assert!(matches!(
        stack.poll_icmp_async(77),
        AsyncUdpProgress::Failed
    ));
    assert!(stack.async_icmp.is_none());
    let mut stack = resolving_echo();
    for tick in [26, 51] {
        assert!(matches!(
            stack.poll_icmp_async(tick),
            AsyncUdpProgress::Pending
        ));
    }
    assert_eq!(stack.device.outgoing.len(), 4); // ARP + three echo requests.
    assert!(matches!(
        stack.poll_icmp_async(76),
        AsyncUdpProgress::Failed
    ));
    assert!(stack.async_icmp.is_none());
    assert!(stack.rx.owner == PacketOwner::Free);
    let mut stack = resolving_echo();
    stack.device.fail_transmit = true;
    assert!(matches!(
        stack.poll_icmp_async(26),
        AsyncUdpProgress::Failed
    ));
    assert!(stack.async_icmp.is_none());
    let (mut stack, passive) = connected();
    assert!(stack.start_icmp_async([10, 0, 0, 2], b"echo", 0));
    assert!(matches!(
        stack.poll_icmp_async(0),
        AsyncUdpProgress::Pending
    ));
    assert!(stack.stream_slot(passive).is_some());
    stack.cancel_socket_async();
    stack.cancel_tcp_passive_stream(passive);
    assert!(stack.passive_streams.iter().all(Option::is_none));
}

#[test]
fn icmp_echo_maximum_payload_completes_and_deadline_rejects_late_reply() {
    let mut stack = stack();
    assert!(stack.start_icmp_async([10, 0, 0, 2], &[7; 128], 0));
    stack.async_icmp.as_mut().unwrap().phase = AsyncUdpPhase::Response { mac: [2; 6] };
    let operation = stack.async_icmp.unwrap();
    let frame = icmp_reply(
        &stack,
        operation.target,
        stack.address,
        &echo_packet(operation),
    );
    stack.device.incoming.push_back(frame);
    assert!(matches!(
        stack.poll_icmp_async(0),
        AsyncUdpProgress::Complete { len: 128, .. }
    ));
    let mut stack = resolving_echo();
    let operation = stack.async_icmp.unwrap();
    for tick in [26, 51] {
        assert!(matches!(
            stack.poll_icmp_async(tick),
            AsyncUdpProgress::Pending
        ));
    }
    let frame = icmp_reply(
        &stack,
        operation.target,
        stack.address,
        &echo_packet(operation),
    );
    stack.device.incoming.push_back(frame);
    assert!(matches!(
        stack.poll_icmp_async(76),
        AsyncUdpProgress::Failed
    ));
    assert!(stack.async_icmp.is_none());
}

#[test]
fn icmp_echo_cancellation_rejects_delayed_reply_and_never_reuses_exhausted_tags() {
    let mut stack = resolving_echo();
    let old = stack.async_icmp.unwrap();
    let delayed = icmp_reply(&stack, old.target, stack.address, &echo_packet(old));
    stack.cancel_socket_async();
    assert!(stack.async_icmp.is_none());
    assert!(stack.start_icmp_async(old.target, b"echo", 2));
    // Resolve is independently covered above; seed only the peer route here.
    stack.async_icmp.as_mut().unwrap().phase = old.phase;
    stack.device.incoming.push_back(delayed);
    assert!(matches!(
        stack.poll_icmp_async(2),
        AsyncUdpProgress::Pending
    ));
    assert_ne!(stack.async_icmp.unwrap().tag, old.tag);
    stack.cancel_socket_async();
    stack.next_icmp_tag = u32::MAX;
    assert!(stack.start_icmp_async(old.target, b"echo", 3));
    assert_eq!(stack.async_icmp.unwrap().tag, u32::MAX);
    stack.cancel_socket_async();
    assert!(!stack.start_icmp_async(old.target, b"echo", 4));
    assert!(stack.async_icmp.is_none());
    assert!(stack.start_udp_async(old.target, 53, b"query", 4));
}

#[path = "network_persist_tests.rs"]
mod persist;

#[test]
fn invalid_passive_sources_cannot_reserve_slots_or_provoke_replies() {
    let mut stack = stack();
    stack.subnet = [255, 255, 255, 0];
    for source in [
        [0; 4],
        [0, 1, 2, 3],
        [127, 0, 0, 1],
        [224, 0, 0, 1],
        [239, 255, 0, 1],
        [240, 0, 0, 1],
        [255; 4],
        [10, 0, 0, 255],
    ] {
        let mut peer = peer(40000);
        peer.target = u32::from_be_bytes(source);
        packet(&mut stack, peer, 1000, 0, 0x02, 65535, &[], 1);
        assert!(stack.pending_syns.iter().all(Option::is_none));
        assert!(stack.passive_tcp.iter().all(Option::is_none));
        assert!(stack.passive_streams.iter().all(Option::is_none));
        assert!(stack.device.outgoing.is_empty());
        assert!(stack.rx.owner == PacketOwner::Free);
    }
    let peer = peer(40000);
    packet(&mut stack, peer, 1000, 0, 0x02, 65535, &[], 2);
    assert!(matches!(
        stack.poll_tcp_passive(2),
        PassiveTcpProgress::Syn(_)
    ));
}

#[path = "network_option_tests.rs"]
pub(super) mod option;

#[test]
fn udp_reply_survives_passive_pump_and_active_scan_has_fixed_frame_budget() {
    let (mut stack, passive) = connected();
    assert!(stack.start_udp_async([10, 0, 0, 2], 9000, b"query", 0));
    stack.async_udp.as_mut().unwrap().phase = AsyncUdpPhase::Response { mac: [2; 6] };
    stack.async_udp.as_mut().unwrap().deadline = 25;
    let operation = stack.async_udp.unwrap();
    let mut sender = self::stack();
    sender.address = operation.target;
    sender
        .send_udp_raw(
            stack.device.mac(),
            sender.address,
            stack.address,
            operation.remote_port,
            operation.local_port,
            b"answer",
        )
        .unwrap();
    stack
        .device
        .incoming
        .push_back(sender.device.outgoing.pop().unwrap());
    stack.pump_passive_rx(1);
    assert!(
        matches!(stack.poll_udp_async(1), AsyncUdpProgress::Complete { bytes, len: 6 } if &bytes[..6] == b"answer")
    );
    assert!(stack.stream_slot(passive).is_some());
    assert!(stack.start_udp_async(operation.target, 9000, b"again", 2));
    for _ in 0..32 {
        stack
            .device
            .incoming
            .push_back(wire_frame(&stack, passive, 999, 5000, 0x18, 256, b"x"));
    }
    let sent = stack.device.outgoing.len();
    assert!(matches!(stack.poll_udp_async(2), AsyncUdpProgress::Pending));
    assert_eq!(
        stack.device.incoming.len(),
        24,
        "one active poll scans at most eight frames"
    );
    // Eight bounded duplicate replies plus this request's first ARP.
    assert_eq!(stack.device.outgoing.len() - sent, 9);
    assert!(matches!(stack.poll_udp_async(2), AsyncUdpProgress::Pending));
    assert_eq!(stack.device.incoming.len(), 16);
    assert_eq!(
        stack.device.outgoing.len() - sent,
        9,
        "same-tick polling cannot replenish an owner's work"
    );
    stack.cancel_socket_async();
    stack.cancel_tcp_passive_stream(passive);
    assert!(stack.passive_streams.iter().all(Option::is_none));
}

#[test]
fn retained_icmp_reply_expires_with_request_and_cannot_cross_protocol_reuse() {
    let mut stack = resolving_echo();
    let operation = stack.async_icmp.unwrap();
    stack.async_icmp.as_mut().unwrap().attempts = RETRIES;
    stack.device.incoming.push_back(icmp_reply(
        &stack,
        operation.target,
        stack.address,
        &echo_packet(operation),
    ));
    stack.pump_passive_rx(operation.deadline);
    assert!(!matches!(stack.active_rx.owner, PacketOwner::Free));
    assert!(matches!(
        stack.poll_icmp_async(operation.deadline),
        AsyncUdpProgress::Failed
    ));
    assert!(matches!(stack.active_rx.owner, PacketOwner::Free));
    assert!(stack.start_udp_async(operation.target, 9000, b"replacement", operation.deadline));
    assert!(matches!(
        stack.poll_udp_async(operation.deadline),
        AsyncUdpProgress::Pending
    ));
    assert!(matches!(
        stack.async_udp.unwrap().phase,
        AsyncUdpPhase::Resolve
    ));
    stack.cancel_socket_async();
}

#[test]
fn malformed_tcp_options_cannot_mutate_a_stream_but_unknown_valid_options_deliver() {
    let (mut stack, peer) = connected();
    for (options, valid) in [([30, 0, 0, 0], false), ([30, 4, 0xab, 0xcd], true)] {
        // Real Ethernet/IPv4/TCP bytes, with correct checksums: rejection must
        // come from option structure, not an accidentally corrupted packet.
        let mut segment = [0u8; 28];
        segment[..2].copy_from_slice(&peer.remote_port.to_be_bytes());
        segment[2..4].copy_from_slice(&peer.local_port.to_be_bytes());
        segment[4..8].copy_from_slice(&1000u32.to_be_bytes());
        segment[8..12].copy_from_slice(&5000u32.to_be_bytes());
        segment[12] = 6 << 4;
        segment[13] = 0x18;
        segment[14..16].copy_from_slice(&256u16.to_be_bytes());
        segment[20..24].copy_from_slice(&options);
        segment[24..].copy_from_slice(b"safe");
        let checksum = transport_checksum(peer.target.to_be_bytes(), stack.address, 6, &segment);
        segment[16..18].copy_from_slice(&checksum.to_be_bytes());
        let mut sender = self::stack();
        sender.address = peer.target.to_be_bytes();
        assert!(sender.send_ipv4(stack.device.mac(), stack.address, 6, &segment));
        stack
            .device
            .incoming
            .push_back(sender.device.outgoing.pop().unwrap());
        stack.pump_passive_rx(1);
        assert_eq!(op(&stack).receive_len, if valid { 4 } else { 0 });
        assert_eq!(op(&stack).remote_sequence, if valid { 1004 } else { 1000 });
        assert!(!op(&stack).failed);
    }
    assert_eq!(&op(&stack).receive[..4], b"safe");
}
