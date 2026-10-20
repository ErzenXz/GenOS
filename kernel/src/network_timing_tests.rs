//! Deterministic Ethernet regressions for the production passive timer path.
use super::*;

const OWNER: SocketOwner = SocketOwner {
    slot: 0,
    incarnation: 1,
};

fn connected() -> (NetworkStack, TcpServerPeer) {
    let mut stack = NetworkStack::new();
    stack.available = true;
    stack.address = [10, 0, 0, 1];
    let peer = TcpServerPeer {
        target: u32::from_be_bytes([10, 0, 0, 2]),
        remote_port: 40000,
        local_port: 18081,
        source_mac: [2, 0, 0, 0, 0, 2],
        remote_sequence: 1000,
        local_sequence: 5000,
    };
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
    (stack, peer)
}

fn operation(stack: &NetworkStack) -> PassiveTcpStreamOperation {
    stack.passive_streams[0].unwrap()
}

fn acknowledge(stack: &mut NetworkStack, peer: TcpServerPeer, ack: u32, tick: u64) {
    let mut sender = NetworkStack::new();
    sender.available = true;
    sender.address = peer.target.to_be_bytes();
    sender
        .send_tcp_with_window(
            stack.device.mac(),
            stack.address,
            peer.remote_port,
            peer.local_port,
            peer.remote_sequence,
            ack,
            0x10,
            &[],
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
fn wire_ack_samples_follow_srtt_rttvar_and_one_second_floor() {
    let (mut stack, peer) = connected();
    let mut sequence = peer.local_sequence;
    for (sent, acked, expected) in [(2, 42, 120), (43, 123, 145), (124, 134, 151)] {
        assert!(stack.start_tcp_passive_stream_send(peer, b"sample", sent));
        sequence += 6;
        acknowledge(&mut stack, peer, sequence, acked);
        assert_eq!(operation(&stack).rto_ticks, expected);
        assert!(operation(&stack).send_completed);
        assert!(stack.consume_tcp_passive_stream_send(peer));
    }
    stack.cancel_tcp_passive_stream(peer);
    assert!(stack.passive_streams.iter().all(Option::is_none));
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 135));
    assert_eq!(
        operation(&stack).rto_ticks,
        100,
        "slot reuse clears estimator"
    );
}

#[test]
fn wire_karn_partial_duplicate_future_ack_and_recovery() {
    let (mut stack, peer) = connected();
    assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 1));
    let initial_deadline = operation(&stack).deadline;
    let frames = stack.device.outgoing.len();
    stack.poll_tcp_passive_stream(initial_deadline - 1);
    assert_eq!(stack.device.outgoing.len(), frames, "no early retransmit");
    stack.poll_tcp_passive_stream(initial_deadline);
    assert_eq!(operation(&stack).rto_ticks, 200);
    for ack in [5000, 4999, 5007] {
        let before = operation(&stack);
        acknowledge(&mut stack, peer, ack, initial_deadline + 1);
        assert_eq!(operation(&stack).deadline, before.deadline);
        assert_eq!(operation(&stack).rto_ticks, before.rto_ticks);
    }
    acknowledge(&mut stack, peer, 5002, initial_deadline + 2);
    assert_eq!(operation(&stack).rto_ticks, 200);
    assert_eq!(operation(&stack).deadline, initial_deadline + 202);
    acknowledge(&mut stack, peer, 5006, initial_deadline + 3);
    assert_eq!(
        operation(&stack).rto_ticks,
        200,
        "Karn excludes entire flight"
    );
    assert!(stack.consume_tcp_passive_stream_send(peer));
    assert!(stack.start_tcp_passive_stream_send(peer, b"new", initial_deadline + 4));
    acknowledge(&mut stack, peer, 5009, initial_deadline + 5);
    assert_eq!(
        operation(&stack).rto_ticks,
        100,
        "fresh flight collapses backoff"
    );
}

#[test]
fn wire_timeout_budget_cleans_up_and_device_failure_does_not_keep_timer() {
    let (mut stack, peer) = connected();
    assert!(stack.start_tcp_passive_stream_send(peer, b"lost", 1));
    for expected in [200, 400] {
        let deadline = operation(&stack).deadline;
        stack.poll_tcp_passive_stream(deadline);
        assert_eq!(operation(&stack).rto_ticks, expected);
    }
    let exhausted = operation(&stack).deadline;
    assert_eq!(exhausted, 701);
    assert!(matches!(
        stack.poll_tcp_passive_stream(exhausted),
        PassiveTcpStreamProgress::Failed(p) if p == peer
    ));
    assert!(stack.passive_streams.iter().all(Option::is_none));
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, exhausted + 1));
    assert_eq!(operation(&stack).rto_ticks, 100);
    stack.device.fail_transmit = true;
    assert!(!stack.start_tcp_passive_stream_send(peer, b"failed", exhausted + 2));
    assert!(matches!(
        stack.poll_tcp_passive_stream(exhausted + 3),
        PassiveTcpStreamProgress::Failed(p) if p == peer
    ));
    assert!(stack.passive_streams.iter().all(Option::is_none));
}
