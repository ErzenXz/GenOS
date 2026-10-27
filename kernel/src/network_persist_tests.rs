use super::*;

fn contracted_flight(initial: u32) -> (NetworkStack, TcpServerPeer) {
    let mut stack = stack();
    let mut peer = peer(40000);
    peer.local_sequence = initial;
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
    packet(&mut stack, peer, 1000, initial, 0x10, 3, &[], 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 2));
    packet(&mut stack, peer, 1000, initial, 0x10, 0, &[], 3);
    assert_eq!(op(&stack).send_flight, 3);
    assert_eq!(op(&stack).persist_deadline, 103);
    (stack, peer)
}

#[test]
fn contracted_flight_persists_while_responsive_and_resumes_exact_prefix_across_wrap() {
    for initial in [5000_u32, u32::MAX - 1] {
        let (mut stack, peer) = contracted_flight(initial);
        let estimator = op(&stack).rtt;
        let cwnd = op(&stack).congestion_window;
        let mut tick = 3;
        for _ in 0..20 {
            let probe = op(&stack).persist_deadline;
            let sent = stack.device.outgoing.len();
            stack.poll_tcp_passive_stream(probe - 1);
            assert_eq!(
                stack.device.outgoing.len(),
                sent,
                "no early ordinary retry/probe"
            );
            stack.poll_tcp_passive_stream(probe);
            assert_eq!(last_tcp(&stack).sequence, initial);
            assert_eq!(
                last_tcp(&stack).payload,
                b"a",
                "only one unacknowledged byte"
            );
            tick = probe + 1;
            packet(&mut stack, peer, 1000, initial, 0x10, 0, &[], tick);
            assert_eq!(op(&stack).attempts, 1, "probes do not consume data retries");
            assert_eq!(
                op(&stack).send_flight,
                3,
                "keep original ACK high-water mark"
            );
            assert_eq!(op(&stack).send_len, 6);
            assert!(op(&stack).deadline > op(&stack).persist_deadline);
        }
        assert!(tick > 60_000);
        assert_eq!(stack.tcp_retransmissions, 0);
        assert_eq!(stack.tcp_congestion_events, 0);
        assert_eq!(op(&stack).rtt, estimator);
        assert_eq!(op(&stack).congestion_window, cwnd);
        // Reopening cannot emit unsent bytes beyond a full remaining window.
        packet(&mut stack, peer, 1000, initial, 0x10, 3, &[], tick + 1);
        assert_eq!(op(&stack).deadline, tick + 101);
        let deadline = op(&stack).deadline;
        let sent = stack.device.outgoing.len();
        stack.poll_tcp_passive_stream(deadline - 1);
        assert_eq!(stack.device.outgoing.len(), sent);
        stack.poll_tcp_passive_stream(deadline);
        assert_eq!(last_tcp(&stack).sequence, initial);
        assert_eq!(last_tcp(&stack).payload, b"abc");
        assert_eq!(op(&stack).attempts, 2);
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(3),
            0x10,
            3,
            &[],
            deadline + 1,
        );
        assert_eq!(
            op(&stack).congestion_window,
            PASSIVE_TCP_MSS,
            "probe ACK never grows cwnd"
        );
        stack.poll_tcp_passive_stream(deadline + 1);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(3));
        assert_eq!(last_tcp(&stack).payload, b"def");
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(6),
            0x10,
            3,
            &[],
            deadline + 2,
        );
        assert!(stack.consume_tcp_passive_stream_send(peer));
        stack.cancel_tcp_passive_stream(peer);
        assert_eq!(stack.passive_owner_count(OWNER), 0);
    }
}

#[test]
fn contraction_keeps_multiple_publications_ack_authority_and_never_acks_unsent_tail() {
    for initial in [5000_u32, u32::MAX - 2] {
        let (mut stack, peer) = contracted_flight(initial);
        packet(&mut stack, peer, 1000, initial, 0x10, 5, &[], 4);
        stack.poll_tcp_passive_stream(4);
        assert_eq!(last_tcp(&stack).payload, b"de");
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(1),
            0x10,
            0,
            &[],
            5,
        );
        assert_eq!(op(&stack).send_flight, 4);
        assert_eq!(op(&stack).send_len, 5);
        let cwnd = op(&stack).congestion_window;
        stack.poll_tcp_passive_stream(105);
        assert_eq!(last_tcp(&stack).payload, b"b");
        let deadline = op(&stack).deadline;
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(6),
            0x10,
            128,
            &[],
            106,
        );
        assert_eq!(op(&stack).peer_window, 0);
        assert_eq!(
            op(&stack).deadline,
            deadline,
            "unsent sixth byte has no ACK authority"
        );
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(3),
            0x10,
            0,
            &[],
            107,
        );
        assert_eq!(
            op(&stack).send_flight,
            2,
            "ordinary bytes beyond probe remain ACKable"
        );
        assert_eq!(&op(&stack).send[..3], b"def");
        let next = op(&stack).persist_deadline;
        stack.poll_tcp_passive_stream(next);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(3));
        assert_eq!(last_tcp(&stack).payload, b"d");
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(5),
            0x10,
            0,
            &[],
            next + 1,
        );
        assert_eq!(op(&stack).send_flight, 0);
        assert_eq!(op(&stack).send_len, 1);
        assert_eq!(op(&stack).congestion_window, cwnd);
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(6),
            0x10,
            0,
            &[],
            next + 2,
        );
        assert!(!op(&stack).send_completed, "not yet probed unsent tail");
        let next = op(&stack).persist_deadline;
        stack.poll_tcp_passive_stream(next);
        assert_eq!(last_tcp(&stack).payload, b"f");
        packet(
            &mut stack,
            peer,
            1000,
            initial.wrapping_add(6),
            0x10,
            0,
            &[],
            next + 1,
        );
        assert!(stack.consume_tcp_passive_stream_send(peer));
    }
}

#[test]
fn contracted_flight_invalid_unsolicited_and_silent_replies_cannot_renew_lifetime() {
    let (mut stack, peer) = contracted_flight(5000);
    let deadline = op(&stack).deadline;
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], 100);
    assert_eq!(
        op(&stack).deadline,
        deadline,
        "unsolicited ACK buys no lifetime"
    );
    stack.poll_tcp_passive_stream(103);
    for (seq, ack) in [(999, 5000), (1000, 5004), (1001, 5000)] {
        packet(&mut stack, peer, seq, ack, 0x10, 0, &[], 104);
        assert_eq!(op(&stack).deadline, deadline);
    }
    assert!(
        matches!(stack.poll_tcp_passive_stream(deadline), PassiveTcpStreamProgress::Failed(p) if p == peer)
    );
    assert_eq!(stack.passive_owner_count(OWNER), 0);
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, deadline + 1));
    assert_eq!(op(&stack).send_flight, 0);
    assert_eq!(op(&stack).send_len, 0);
    assert!(op(&stack).send.iter().all(|byte| *byte == 0));
    assert!(!op(&stack).persist_probe_outstanding);
}

#[test]
fn delayed_data_acks_cannot_shorten_capped_persist_silence_deadline() {
    let (mut stack, peer) = contracted_flight(5000);
    let mut last_probe = 0;
    for _ in 0..8 {
        last_probe = op(&stack).persist_deadline;
        stack.poll_tcp_passive_stream(last_probe);
        packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], last_probe + 1);
    }
    assert_eq!(
        op(&stack).persist_deadline - last_probe,
        kernel::tcp_timing::MAX_RTO_TICKS
    );
    assert!(!op(&stack).persist_probe_outstanding);
    let silence = op(&stack).deadline;
    // Delayed data ACKs have progress authority, but cannot replace a long
    // persist silence deadline with the shorter ordinary retransmission timer.
    packet(&mut stack, peer, 1000, 5001, 0x10, 0, &[], last_probe + 2);
    assert_eq!(op(&stack).send_flight, 2);
    assert_eq!(op(&stack).deadline, silence);
    let next_probe = op(&stack).persist_deadline;
    stack.poll_tcp_passive_stream(next_probe);
    assert_eq!(last_tcp(&stack).payload, b"b");
    packet(&mut stack, peer, 1000, 5001, 0x10, 0, &[], next_probe + 1);
    let silence = op(&stack).deadline;
    packet(&mut stack, peer, 1000, 5003, 0x10, 0, &[], next_probe + 2);
    assert_eq!(op(&stack).send_flight, 0);
    assert_eq!(op(&stack).send_len, 3);
    assert_eq!(
        op(&stack).deadline,
        silence,
        "draining prefix must preserve queued persist"
    );
    let next_probe = op(&stack).persist_deadline;
    stack.poll_tcp_passive_stream(next_probe);
    assert_eq!(last_tcp(&stack).sequence, 5003);
    assert_eq!(last_tcp(&stack).payload, b"d");
    stack.cancel_tcp_passive_stream(peer);
    assert!(stack.passive_streams.iter().all(Option::is_none));
}

#[test]
fn duplex_control_sequence_includes_unacknowledged_new_persist_byte_across_wrap() {
    for initial in [5000_u32, u32::MAX] {
        let mut stack = stack();
        let mut peer = peer(40000);
        peer.local_sequence = initial;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        packet(&mut stack, peer, 1000, initial, 0x10, 0, &[], 1);
        assert!(stack.start_tcp_passive_stream_send(peer, b"pending", 2));
        stack.poll_tcp_passive_stream(102);
        assert_eq!(op(&stack).send_flight, 0);
        assert!(op(&stack).persist_byte_sent);
        packet(&mut stack, peer, 1000, initial, 0x18, 0, b"read", 103);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(1));
        assert_eq!(last_tcp(&stack).acknowledgment, 1004);
        assert!(stack.consume_tcp_passive_stream_receive(peer));
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(1));
        packet(&mut stack, peer, 1005, 0, 0x04, 0, &[], 104);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(1));
        assert_eq!(
            op(&stack).send_len,
            7,
            "control packets never retire probe bytes"
        );
        stack.cancel_tcp_passive_stream(peer);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(1));
        assert_eq!(stack.passive_owner_count(OWNER), 0);
    }
}

#[test]
fn reopening_ack_at_silence_deadline_drains_flight_and_publishes_queued_tail() {
    for initial in [5000_u32, u32::MAX - 1] {
        for probe_only in [false, true] {
            let (mut stack, peer, acknowledged) = if probe_only {
                let mut stack = stack();
                let mut peer = peer(40000);
                peer.local_sequence = initial;
                assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
                packet(&mut stack, peer, 1000, initial, 0x10, 0, &[], 1);
                assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 2));
                stack.poll_tcp_passive_stream(102);
                (stack, peer, 1)
            } else {
                let (stack, peer) = contracted_flight(initial);
                (stack, peer, 3)
            };
            let deadline = op(&stack).deadline;
            // RX is processed before expiry. This valid progress/window ACK
            // must establish the next data timer even at the old deadline.
            let frame = wire_frame(
                &stack,
                peer,
                1000,
                initial.wrapping_add(acknowledged),
                0x10,
                3,
                &[],
            );
            stack.device.incoming.push_back(frame);
            assert!(
                matches!(
                    stack.poll_tcp_passive_stream(deadline),
                    PassiveTcpStreamProgress::Pending
                ),
                "reopening ACK must publish queued tail at old silence deadline"
            );
            assert_eq!(
                last_tcp(&stack).sequence,
                initial.wrapping_add(acknowledged)
            );
            assert_eq!(
                last_tcp(&stack).payload,
                if probe_only { b"bcd" } else { b"def" }
            );
            assert_eq!(op(&stack).send_flight, 3);
            assert_eq!(op(&stack).deadline, deadline + op(&stack).rto_ticks);
            assert!(!op(&stack).failed);
            assert!(!op(&stack).reset);
            stack.cancel_tcp_passive_stream(peer);
            assert_eq!(stack.passive_owner_count(OWNER), 0);
        }
    }
}

#[test]
fn contraction_preserves_prior_data_loss_budget_on_reopening() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1000, 5000, 0x10, 3, &[], 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 2));
    stack.poll_tcp_passive_stream(102);
    assert_eq!(op(&stack).attempts, 2);
    assert_eq!(op(&stack).rto_ticks, 200);
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], 103);
    stack.poll_tcp_passive_stream(303);
    assert_eq!(last_tcp(&stack).payload, b"a");
    packet(&mut stack, peer, 1000, 5000, 0x10, 0, &[], 304);
    packet(&mut stack, peer, 1000, 5000, 0x10, 3, &[], 305);
    assert_eq!(op(&stack).attempts, 2);
    assert_eq!(op(&stack).deadline, 505);
    stack.poll_tcp_passive_stream(505);
    assert_eq!(last_tcp(&stack).payload, b"abc");
    assert_eq!(op(&stack).attempts, 3);
    assert!(
        matches!(stack.poll_tcp_passive_stream(905), PassiveTcpStreamProgress::Failed(p) if p == peer)
    );
    assert_eq!(stack.passive_streams.iter().flatten().count(), 0);
}

#[test]
fn contracted_flight_probe_failure_cancellation_and_reset_release_only_its_owner() {
    for termination in 0..3 {
        let (mut stack, peer) = contracted_flight(5000);
        let sibling = self::peer(40001);
        assert!(stack.start_tcp_passive_stream(sibling, EarlyStreamData::empty(), OWNER, 4));
        if termination == 0 {
            stack.device.fail_transmit = true;
            stack.poll_tcp_passive_stream(103);
            assert!(op(&stack).failed);
            assert!(
                matches!(stack.poll_tcp_passive_stream(104), PassiveTcpStreamProgress::Failed(p) if p == peer)
            );
        } else if termination == 1 {
            stack.cancel_tcp_passive_stream(peer);
        } else {
            packet(&mut stack, peer, 1000, 0, 0x04, 0, &[], 103);
            assert!(
                matches!(stack.poll_tcp_passive_stream(104), PassiveTcpStreamProgress::Reset(p) if p == peer)
            );
        }
        assert!(stack.stream_slot(peer).is_none());
        assert!(stack.stream_slot(sibling).is_some());
        stack.device.fail_transmit = false;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 105));
        assert_eq!(op(&stack).send_flight, 0);
        assert_eq!(op(&stack).attempts, 0);
        assert!(!op(&stack).persist_byte_sent);
        packet(&mut stack, sibling, 1000, 5000, 0x18, 256, b"live", 106);
        assert!(stack.consume_tcp_passive_stream_receive(sibling));
        stack.cancel_tcp_passive_stream(peer);
        stack.cancel_tcp_passive_stream(sibling);
        assert_eq!(stack.passive_owner_count(OWNER), 0);
    }
}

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
