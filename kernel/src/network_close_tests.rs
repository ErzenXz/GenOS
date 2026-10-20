//! Wire regressions for the bounded close lifecycle. These do not establish
//! TIME-WAIT retention, which remains outside the implemented profile.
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
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 5));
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
