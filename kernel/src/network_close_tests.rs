//! Wire regressions for close, slot reclamation and sequence-space lifetime.
use super::*;

const OWNER: SocketOwner = SocketOwner {
    slot: 0,
    incarnation: 1,
};

fn connected(local_sequence: u32) -> (NetworkStack, TcpServerPeer) {
    let mut stack = NetworkStack::new();
    stack.available = true;
    stack.address = [10, 0, 0, 1];
    let peer = TcpServerPeer {
        target: u32::from_be_bytes([10, 0, 0, 2]),
        remote_port: 40000,
        local_port: 18081,
        source_mac: [2, 0, 0, 0, 0, 2],
        remote_sequence: 1000,
        local_sequence,
    };
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
    (stack, peer)
}

fn operation(stack: &NetworkStack, peer: TcpServerPeer) -> PassiveTcpStreamOperation {
    stack.passive_streams[stack.stream_slot(peer).unwrap()].unwrap()
}

fn packet(
    stack: &mut NetworkStack,
    peer: TcpServerPeer,
    sequence: u32,
    acknowledgment: u32,
    flags: u8,
    payload: &[u8],
    tick: u64,
) {
    let mut sender = NetworkStack::new();
    sender.available = true;
    sender.address = peer.target.to_be_bytes();
    sender
        .send_tcp_with_window(
            stack.device.mac(),
            stack.address,
            peer.remote_port,
            peer.local_port,
            sequence,
            acknowledgment,
            flags,
            payload,
            256,
        )
        .unwrap();
    stack
        .device
        .incoming
        .push_back(sender.device.outgoing.pop().unwrap());
    stack.pump_passive_rx(tick);
}

#[test]
fn local_first_close_preserves_receive_half_and_wraps_fin_sequence() {
    for initial in [5000_u32, u32::MAX] {
        let (mut stack, peer) = connected(initial);
        assert!(stack.start_tcp_passive_stream_close(peer, 1));
        assert!(!stack.start_tcp_passive_stream_send(peer, b"after FIN", 2));
        let ack = initial.wrapping_add(1);
        packet(&mut stack, peer, 1000, ack, 0x10, &[], 2);
        assert!(operation(&stack, peer).fin_acked);
        assert!(matches!(
            stack.poll_tcp_passive_stream(2),
            PassiveTcpStreamProgress::Pending
        ));
        packet(&mut stack, peer, 1000, ack, 0x18, b"response", 3);
        match stack.poll_tcp_passive_stream(3) {
            PassiveTcpStreamProgress::Received {
                peer: received,
                bytes,
                len,
            } => {
                assert_eq!(received, peer);
                assert_eq!(&bytes[..len], b"response");
            }
            _ => panic!("receive half did not survive local FIN"),
        }
        assert!(stack.consume_tcp_passive_stream_receive(peer));
        packet(&mut stack, peer, 1008, ack, 0x11, &[], 4);
        assert!(
            matches!(stack.poll_tcp_passive_stream(4), PassiveTcpStreamProgress::Closed(closed) if closed == peer)
        );
        assert!(stack.finish_tcp_passive_stream(peer));
        let sibling = TcpServerPeer {
            remote_port: peer.remote_port + 1,
            ..peer
        };
        assert!(stack.start_tcp_passive_stream(sibling, EarlyStreamData::empty(), OWNER, 5));
        assert!(!stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 5));
        assert!(stack.start_tcp_passive_stream(
            peer,
            EarlyStreamData::empty(),
            OWNER,
            4 + TIME_WAIT_TICKS
        ));
    }
}

#[test]
fn simultaneous_close_waits_for_exact_fin_ack_and_retransmits_fin() {
    let (mut stack, peer) = connected(5000);
    assert!(stack.start_tcp_passive_stream_close(peer, 1));
    packet(&mut stack, peer, 1000, 5000, 0x11, &[], 2);
    assert!(
        matches!(stack.poll_tcp_passive_stream(2), PassiveTcpStreamProgress::PeerClosed(closed) if closed == peer)
    );
    assert!(stack.consume_tcp_passive_peer_close(peer));
    let deadline = operation(&stack, peer).deadline;
    packet(&mut stack, peer, 1000, 5000, 0x11, &[], 3);
    assert!(!operation(&stack, peer).peer_fin_pending);
    assert_eq!(operation(&stack, peer).remote_sequence, 1001);
    assert_eq!(operation(&stack, peer).deadline, deadline);
    for ack in [4999, 5000, 5002] {
        packet(&mut stack, peer, 1001, ack, 0x10, &[], 3);
        assert!(!operation(&stack, peer).fin_acked);
        assert_eq!(operation(&stack, peer).deadline, deadline);
    }
    let before = stack.device.outgoing.len();
    assert!(matches!(
        stack.poll_tcp_passive_stream(deadline - 1),
        PassiveTcpStreamProgress::Pending
    ));
    assert_eq!(stack.device.outgoing.len(), before);
    assert!(matches!(
        stack.poll_tcp_passive_stream(deadline),
        PassiveTcpStreamProgress::Pending
    ));
    let ip = parse_ipv4_frame(stack.device.outgoing.last().unwrap()).unwrap();
    assert!(net::transport_checksum_valid(
        ip.source,
        ip.destination,
        6,
        ip.payload
    ));
    let fin = parse_tcp(ip.payload).unwrap();
    assert_eq!(fin.flags & 0x11, 0x11);
    assert_eq!(fin.sequence, 5000);
    assert_eq!(fin.acknowledgment, 1001);
    assert!(fin.payload.is_empty());
    packet(&mut stack, peer, 1001, 5001, 0x10, &[], deadline + 1);
    assert!(
        matches!(stack.poll_tcp_passive_stream(deadline + 1), PassiveTcpStreamProgress::Closed(closed) if closed == peer)
    );
    assert!(stack.finish_tcp_passive_stream(peer));
}

#[test]
fn fin_retry_exhaustion_releases_only_its_slot_and_allows_reuse() {
    let (mut stack, peer) = connected(5000);
    let sibling = TcpServerPeer {
        remote_port: 40001,
        ..peer
    };
    assert!(stack.start_tcp_passive_stream(sibling, EarlyStreamData::empty(), OWNER, 0));
    assert!(stack.start_tcp_passive_stream_close(peer, 1));
    for attempt in 1..RETRIES {
        let deadline = operation(&stack, peer).deadline;
        // The sibling remains useful while the closed sender loses every ACK.
        packet(
            &mut stack,
            sibling,
            1000 + (attempt - 1) as u32,
            5000,
            0x18,
            b"x",
            deadline,
        );
        assert!(
            matches!(stack.poll_tcp_passive_stream(deadline), PassiveTcpStreamProgress::Received { peer: received, .. } if received == sibling)
        );
        assert!(stack.consume_tcp_passive_stream_receive(sibling));
        assert_eq!(operation(&stack, peer).attempts, attempt + 1);
    }
    let deadline = operation(&stack, peer).deadline;
    assert!(
        matches!(stack.poll_tcp_passive_stream(deadline), PassiveTcpStreamProgress::Failed(failed) if failed == peer)
    );
    assert!(stack.stream_slot(peer).is_none());
    assert!(stack.stream_slot(sibling).is_some());
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, deadline));
    stack.cancel_tcp_passive_stream(peer);
    stack.cancel_tcp_passive_stream(sibling);
    assert!(stack.passive_streams.iter().all(Option::is_none));
    assert_eq!(stack.passive_owner_count(OWNER), 0);
}

#[test]
fn failed_fin_publication_can_be_cancelled_without_retaining_owner_budget() {
    let (mut stack, peer) = connected(5000);
    stack.device.fail_transmit = true;
    assert!(!stack.start_tcp_passive_stream_close(peer, 1));
    stack.cancel_tcp_passive_stream(peer);
    assert!(stack.passive_streams.iter().all(Option::is_none));
    assert_eq!(stack.passive_owner_count(OWNER), 0);
    stack.device.fail_transmit = false;
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 2));
    assert!(stack.start_tcp_passive_stream_close(peer, 3));
    stack.cancel_tcp_passive_stream(peer);
    assert!(stack.passive_streams.iter().all(Option::is_none));
}

#[test]
fn initial_fin_preserves_receive_window_and_current_retransmission_timer() {
    let (mut stack, peer) = connected(5000);
    packet(&mut stack, peer, 1000, 5000, 0x18, b"buffered", 1);
    let index = stack.stream_slot(peer).unwrap();
    let rto = operation(&stack, peer).rto_ticks.saturating_mul(2);
    // The close timer must use the estimator's current value, including a
    // value backed off by a preceding data flight.
    stack.passive_streams[index].as_mut().unwrap().rto_ticks = rto;
    assert!(stack.start_tcp_passive_stream_close(peer, 2));
    assert_eq!(operation(&stack, peer).deadline, 2 + rto);
    let ip = parse_ipv4_frame(stack.device.outgoing.last().unwrap()).unwrap();
    let fin = parse_tcp(ip.payload).unwrap();
    assert_eq!(fin.window, receive_window(&operation(&stack, peer)));
    assert_eq!(fin.acknowledgment, 1008);
    assert_eq!(operation(&stack, peer).receive_len, 8);
    stack.cancel_tcp_passive_stream(peer);
    assert_eq!(stack.passive_owner_count(OWNER), 0);
}

#[test]
fn time_wait_reacks_only_exact_fin_and_blocks_tuple_until_restarted_deadline() {
    let (mut stack, peer) = connected(u32::MAX);
    assert!(stack.start_tcp_passive_stream_close(peer, 1));
    packet(&mut stack, peer, 1000, 0, 0x11, &[], 2);
    assert!(matches!(
        stack.poll_tcp_passive_stream(2),
        PassiveTcpStreamProgress::Closed(_)
    ));
    assert!(stack.finish_tcp_passive_stream(peer));
    assert_eq!(stack.passive_owner_count(OWNER), 0);
    let before = stack.device.outgoing.len();
    for (seq, ack, flags) in [(1001, 0, 4), (1001, 0, 2), (999, 0, 0x11), (1000, 1, 0x11)] {
        packet(&mut stack, peer, seq, ack, flags, &[], 3);
    }
    assert_eq!(stack.device.outgoing.len(), before);
    assert!(stack.pending_syns.iter().all(Option::is_none));
    assert_eq!(stack.time_wait[0].unwrap().until, 24002);
    packet(&mut stack, peer, 1000, 0, 0x11, &[], 24001);
    let ack = parse_tcp(
        parse_ipv4_frame(stack.device.outgoing.last().unwrap())
            .unwrap()
            .payload,
    )
    .unwrap();
    assert_eq!(
        (ack.sequence, ack.acknowledgment, ack.flags),
        (0, 1001, 0x10)
    );
    let syn = PassiveTcpSyn {
        mss: PASSIVE_TCP_MSS,
        target: peer.target,
        remote_port: peer.remote_port,
        local_port: peer.local_port,
        remote_sequence: 3000,
        source_mac: peer.source_mac,
    };
    assert!(!stack.start_tcp_passive(syn, OWNER, 48000));
    assert!(stack.start_tcp_passive(syn, OWNER, 48001));
}

#[test]
fn time_wait_capacity_reserves_before_fin_and_releases_on_abort_or_expiry() {
    let (mut stack, mut peer) = connected(5000);
    for i in 0..TIME_WAIT_SLOTS {
        if i != 0 {
            assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        }
        assert!(stack.start_tcp_passive_stream_close(peer, 1));
        if i + 1 == TIME_WAIT_SLOTS {
            let sibling = TcpServerPeer {
                remote_port: 50000,
                ..peer
            };
            assert!(stack.start_tcp_passive_stream(sibling, EarlyStreamData::empty(), OWNER, 1));
            let before = stack.device.outgoing.len();
            assert!(!stack.start_tcp_passive_stream_close(sibling, 1));
            assert_eq!(stack.device.outgoing.len(), before);
            stack.cancel_tcp_passive_stream(peer);
            peer = sibling;
            assert!(stack.start_tcp_passive_stream_close(peer, 1));
        }
        packet(&mut stack, peer, 1000, 5001, 0x11, &[], 2 + i as u64);
        assert!(matches!(
            stack.poll_tcp_passive_stream(2 + i as u64),
            PassiveTcpStreamProgress::Closed(_)
        ));
        assert!(stack.finish_tcp_passive_stream(peer));
        peer.remote_port += 1;
    }
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 20));
    assert!(!stack.start_tcp_passive_stream_close(peer, 20));
    assert!(stack.start_tcp_passive_stream_close(peer, 24002));
    assert!(stack.stop_for_power());
    assert!(stack.time_wait.iter().all(Option::is_none));
}

#[test]
fn passive_syn_ack_loss_transfers_fallback_to_first_data_timer() {
    let (mut stack, peer) = connected(5000);
    stack.cancel_tcp_passive_stream(peer);
    let syn = PassiveTcpSyn {
        mss: PASSIVE_TCP_MSS,
        target: peer.target,
        remote_port: peer.remote_port,
        local_port: peer.local_port,
        remote_sequence: 999,
        source_mac: peer.source_mac,
    };
    assert!(stack.start_tcp_passive(syn, OWNER, 0));
    assert!(matches!(
        stack.poll_tcp_passive(25),
        PassiveTcpProgress::Pending
    ));
    let ack = stack.passive_tcp[0].unwrap().local_sequence.wrapping_add(1);
    packet(&mut stack, peer, 1000, ack, 0x10, &[], 26);
    let PassiveTcpProgress::Established(peer, early) = stack.poll_tcp_passive(26) else {
        panic!()
    };
    assert!(stack.start_tcp_passive_stream(peer, early, OWNER, 26));
    assert!(stack.start_tcp_passive_stream_send(peer, b"x", 27));
    assert_eq!(operation(&stack, peer).deadline, 327);
    assert_eq!(operation(&stack, peer).congestion_window, 128);
    stack.poll_tcp_passive_stream(327);
    assert_eq!(operation(&stack, peer).deadline, 927);
    stack.cancel_tcp_passive_stream(peer);
    assert_eq!(stack.passive_owner_count(OWNER), 0);
}
