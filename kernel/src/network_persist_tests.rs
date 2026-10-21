use super::*;

#[test]
fn responsive_zero_window_survives_capped_probe_backoff_until_application_cancels() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"pending", 2));
    let sibling = self::peer(40001);
    assert!(stack.start_tcp_passive_stream(sibling, EarlyStreamData::empty(), OWNER, 2));
    let mut tick = 2;
    let mut last_interval = 0;
    let mut sibling_sequence = sibling.remote_sequence;
    for _ in 0..20 {
        let probe = op(&stack).persist_deadline;
        // Advance the script chronologically and keep its sibling useful
        // before every idle deadline, even once probes are sixty seconds apart.
        while tick + 100 < probe {
            tick += 100;
            packet(
                &mut stack,
                sibling,
                sibling_sequence,
                5000,
                0x18,
                256,
                b"s",
                tick,
            );
            sibling_sequence = sibling_sequence.wrapping_add(1);
            assert!(stack.consume_tcp_passive_stream_receive(sibling));
            stack.poll_tcp_passive_stream(tick);
        }
        let sent = stack.device.outgoing.len();
        stack.poll_tcp_passive_stream(probe - 1);
        assert_eq!(stack.device.outgoing.len(), sent);
        stack.poll_tcp_passive_stream(probe);
        assert_eq!(last_tcp(&stack).payload, b"p");
        assert_eq!(last_tcp(&stack).sequence, 5000);
        assert_eq!(op(&stack).attempts, 0);
        assert_eq!(op(&stack).send_flight, 0);
        assert_eq!(op(&stack).send_len, 7);
        let interval = op(&stack).persist_deadline - probe;
        assert!(interval >= last_interval);
        assert!(interval <= kernel::tcp_timing::MAX_RTO_TICKS);
        last_interval = interval;
        tick = probe + 1;
        packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], tick);
        assert!(!op(&stack).persist_probe_outstanding);
        assert!(op(&stack).deadline > op(&stack).persist_deadline);
    }
    assert_eq!(last_interval, kernel::tcp_timing::MAX_RTO_TICKS);
    assert!(tick > 60_000);
    assert_eq!(stack.tcp_retransmissions, 0);
    assert_eq!(stack.tcp_congestion_events, 0);
    stack.cancel_tcp_passive_stream(peer);
    assert!(stack.stream_slot(peer).is_none());
    assert!(stack.stream_slot(sibling).is_some());
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, tick));
    assert!(!op(&stack).persist_byte_sent);
    assert!(!op(&stack).persist_probe_outstanding);
}

#[test]
fn persist_probe_ack_retires_only_the_emitted_byte_across_wrap() {
    for initial in [5000, u32::MAX] {
        let mut stack = stack();
        let mut peer = peer(40000);
        peer.local_sequence = initial;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        packet(&mut stack, peer, 1000, initial, 0x10, 0, &[], 1);
        assert!(stack.start_tcp_passive_stream_send(peer, b"abc", 2));
        stack.poll_tcp_passive_stream(102);
        assert_eq!(last_tcp(&stack).sequence, initial);
        assert_eq!(last_tcp(&stack).payload, b"a");
        let timer = op(&stack).rtt;
        let cwnd = op(&stack).congestion_window;
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(2),
            0x10,
            256,
            &[],
            103,
        );
        assert_eq!(op(&stack).send_len, 3, "cannot ACK an unsent second byte");
        assert_eq!(op(&stack).peer_window, 0);
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(1),
            0x10,
            256,
            &[],
            104,
        );
        assert_eq!(&op(&stack).send[..2], b"bc");
        assert_eq!(op(&stack).rtt, timer, "persist ACK is not an RTT sample");
        assert_eq!(op(&stack).congestion_window, cwnd);
        stack.poll_tcp_passive_stream(104);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(1));
        assert_eq!(last_tcp(&stack).payload, b"bc");
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(3),
            0x10,
            256,
            &[],
            105,
        );
        assert!(op(&stack).send_completed);
        assert!(stack.consume_tcp_passive_stream_send(peer));
        stack.cancel_tcp_passive_stream(peer);
        assert_eq!(stack.passive_owner_count(OWNER), 0);
    }
}

#[test]
fn unsolicited_and_invalid_persist_ack_cannot_buy_lifetime_or_hide_device_failure() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"pending", 2));
    let deadline = op(&stack).deadline;
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], 100);
    assert_eq!(op(&stack).deadline, deadline);
    stack.poll_tcp_passive_stream(102);
    for (seq, ack) in [(999, 5000), (1000, 5002), (1001, 5000)] {
        packet(&mut stack, peer, seq, ack, 0x10, 0, &[], 103);
        assert_eq!(op(&stack).deadline, deadline);
    }
    assert!(matches!(stack.poll_tcp_passive_stream(deadline),
        PassiveTcpStreamProgress::Failed(p) if p == peer));
    assert_eq!(stack.passive_owner_count(OWNER), 0);
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, deadline));
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], deadline + 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"new", deadline + 2));
    stack.device.fail_transmit = true;
    let probe = op(&stack).persist_deadline;
    stack.poll_tcp_passive_stream(probe);
    assert!(op(&stack).failed);
    assert!(matches!(stack.poll_tcp_passive_stream(probe),
        PassiveTcpStreamProgress::Failed(p) if p == peer));
    assert_eq!(stack.passive_owner_count(OWNER), 0);
}

#[test]
fn persist_with_long_rto_reaches_first_probe_and_partial_probe_ack_keeps_remaining_bytes() {
    let (mut stack, peer) = connected();
    stack.passive_streams[0].as_mut().unwrap().rto_ticks = kernel::tcp_timing::MAX_RTO_TICKS;
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"abc", 2));
    let first_probe = op(&stack).persist_deadline;
    stack.poll_tcp_passive_stream(first_probe);
    assert_eq!(last_tcp(&stack).payload, b"a");
    packet(&mut stack, peer, 1000, 5001, 0x10, 0, &[], first_probe + 1);
    assert_eq!(&op(&stack).send[..2], b"bc");
    assert_eq!(op(&stack).local_sequence, 5001);
    assert!(op(&stack).deadline > op(&stack).persist_deadline);
    let next_probe = op(&stack).persist_deadline;
    stack.poll_tcp_passive_stream(next_probe);
    assert_eq!(last_tcp(&stack).payload, b"b");
    assert_eq!(last_tcp(&stack).sequence, 5001);
    stack.cancel_tcp_passive_stream(peer);
    assert_eq!(stack.passive_owner_count(OWNER), 0);
}
