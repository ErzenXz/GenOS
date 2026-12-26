//! Wire regressions for several publications sharing one bounded send queue.
use super::*;

fn window(stack: &mut NetworkStack, peer: TcpServerPeer, ack: u32, size: u16, tick: u64) {
    packet(
        stack,
        peer,
        peer.remote_sequence,
        ack,
        0x10,
        size,
        &[],
        tick,
    );
}

fn two_segments(initial: u32) -> (NetworkStack, TcpServerPeer) {
    let mut stack = stack();
    let mut peer = peer(40000);
    peer.local_sequence = initial;
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
    window(&mut stack, peer, initial, 3, 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 2));
    assert_eq!(last_tcp(&stack).payload, b"abc");
    window(&mut stack, peer, initial, 5, 3);
    stack.poll_tcp_passive_stream(3);
    assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(3));
    assert_eq!(last_tcp(&stack).payload, b"de");
    assert_eq!(op(&stack).send_flight, 5);
    assert_eq!(
        op(&stack).deadline,
        102,
        "later publication preserves timer"
    );
    assert_eq!(op(&stack).sent_at, 2);
    assert_eq!(op(&stack).attempts, 1);
    (stack, peer)
}

#[test]
fn expanding_window_publishes_multiple_segments_before_ack_across_wrap() {
    for initial in [5000_u32, u32::MAX - 2] {
        let (mut stack, peer) = two_segments(initial);
        let sent = stack.device.outgoing.len();
        stack.poll_tcp_passive_stream(4);
        assert_eq!(
            stack.device.outgoing.len(),
            sent,
            "subtract outstanding bytes"
        );
        window(&mut stack, peer, initial, 6, 5);
        stack.poll_tcp_passive_stream(5);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(5));
        assert_eq!(last_tcp(&stack).payload, b"f");
        assert_eq!(op(&stack).send_flight, 6);
        assert_eq!(op(&stack).deadline, 102);
        let estimator = op(&stack).rtt;
        let cwnd = op(&stack).congestion_window;
        window(&mut stack, peer, initial.wrapping_add(4), 6, 6);
        assert_eq!(op(&stack).send_flight, 2);
        assert_eq!(&op(&stack).send[..2], b"ef");
        assert_eq!(op(&stack).congestion_window, cwnd);
        window(&mut stack, peer, initial.wrapping_add(6), 6, 7);
        assert_eq!(
            op(&stack).rtt,
            estimator,
            "mixed send times are not sampled"
        );
        assert_eq!(op(&stack).congestion_window, cwnd + PASSIVE_TCP_MSS);
        assert!(stack.consume_tcp_passive_stream_send(peer));
        assert_eq!(op(&stack).stream_sent_bytes, 6);
        let sent = stack.device.outgoing.len();
        stack.poll_tcp_passive_stream(107);
        assert_eq!(stack.device.outgoing.len(), sent, "final ACK stops timer");
        stack.cancel_tcp_passive_stream(peer);
        assert_eq!(stack.passive_owner_count(OWNER), 0);
    }
}

#[test]
fn multi_publication_ack_authority_loss_repacketization_and_karn() {
    for initial in [5000_u32, u32::MAX - 2] {
        let (mut stack, peer) = two_segments(initial);
        let deadline = op(&stack).deadline;
        for ack in [initial.wrapping_sub(1), initial.wrapping_add(6)] {
            window(&mut stack, peer, ack, 128, 4);
            assert_eq!(
                op(&stack).send_flight,
                5,
                "unsent tail has no ACK authority"
            );
            assert_eq!(op(&stack).peer_window, 5);
            assert_eq!(op(&stack).deadline, deadline);
        }
        let mut corrupt = wire_frame(&stack, peer, 1000, initial.wrapping_add(5), 0x10, 128, &[]);
        corrupt[14 + 20 + 8] ^= 1;
        stack.device.incoming.push_back(corrupt);
        stack.pump_passive_rx(5);
        assert_eq!(op(&stack).send_flight, 5);
        window(&mut stack, peer, initial.wrapping_add(4), 1, 6);
        assert_eq!(
            op(&stack).send_flight,
            1,
            "ACK crosses first packet boundary"
        );
        assert_eq!(&op(&stack).send[..2], b"ef");
        let deadline = op(&stack).deadline;
        window(&mut stack, peer, initial.wrapping_add(4), 1, 7);
        let sent = stack.device.outgoing.len();
        stack.poll_tcp_passive_stream(deadline - 1);
        assert_eq!(stack.device.outgoing.len(), sent);
        stack.poll_tcp_passive_stream(deadline);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(4));
        assert_eq!(last_tcp(&stack).payload, b"e", "retry excludes unsent tail");
        let backed_off = op(&stack).rto_ticks;
        window(&mut stack, peer, initial.wrapping_add(5), 1, deadline + 1);
        assert_eq!(op(&stack).rto_ticks, backed_off, "Karn excludes retry");
        assert!(!op(&stack).send_completed);
        stack.poll_tcp_passive_stream(deadline + 1);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(5));
        assert_eq!(last_tcp(&stack).payload, b"f");
        window(&mut stack, peer, initial.wrapping_add(6), 1, deadline + 2);
        assert!(stack.consume_tcp_passive_stream_send(peer));
    }
}

#[test]
fn full_queue_segmentation_backpressure_and_duplex_control_sequence() {
    let (mut stack, peer) = connected();
    window(&mut stack, peer, 5000, 64, 1);
    let bytes: [u8; 128] = core::array::from_fn(|i| i as u8);
    assert!(!stack.start_tcp_passive_stream_send(peer, &[0; 129], 2));
    assert!(stack.start_tcp_passive_stream_send(peer, &bytes, 2));
    assert_eq!(last_tcp(&stack).payload, &bytes[..64]);
    window(&mut stack, peer, 5000, 128, 3);
    stack.poll_tcp_passive_stream(3);
    assert_eq!(last_tcp(&stack).sequence, 5064);
    assert_eq!(last_tcp(&stack).payload, &bytes[64..]);
    assert!(!stack.start_tcp_passive_stream_send(peer, b"overwrite", 4));
    assert!(!stack.start_tcp_passive_stream_close(peer, 4));
    packet(&mut stack, peer, 1000, 5000, 0x18, 128, b"duplex", 4);
    assert_eq!(last_tcp(&stack).sequence, 5128, "data ACK uses SND.NXT");
    assert_eq!(last_tcp(&stack).acknowledgment, 1006);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert_eq!(
        last_tcp(&stack).sequence,
        5128,
        "window update uses SND.NXT"
    );
    packet(&mut stack, peer, 1007, 0, 0x04, 0, &[], 5);
    assert_eq!(last_tcp(&stack).sequence, 5128, "challenge uses SND.NXT");
    packet(&mut stack, peer, 1006, 5128, 0x10, 128, &[], 6);
    assert!(stack.consume_tcp_passive_stream_send(peer));
    assert!(op(&stack).send.iter().all(|byte| *byte == 0));
    assert!(stack.start_tcp_passive_stream_send(peer, b"next", 7));
    assert_eq!(last_tcp(&stack).sequence, 5128);
    assert_eq!(last_tcp(&stack).payload, b"next");
}

#[test]
fn multi_publication_failure_reset_cancel_and_exhaustion_reclaim_owned_queue() {
    for termination in 0..4 {
        let (mut stack, peer) = two_segments(5000);
        let sibling = self::peer(40001);
        assert!(stack.start_tcp_passive_stream(sibling, EarlyStreamData::empty(), OWNER, 4));
        if termination == 0 {
            window(&mut stack, peer, 5000, 6, 5);
            stack.device.fail_transmit = true;
            stack.poll_tcp_passive_stream(5);
            assert_eq!(
                op(&stack).send_flight,
                5,
                "failed publication adds no bytes"
            );
            assert!(
                matches!(stack.poll_tcp_passive_stream(6), PassiveTcpStreamProgress::Failed(p) if p == peer)
            );
        } else if termination == 1 {
            stack.cancel_tcp_passive_stream(peer);
            assert_eq!(last_tcp(&stack).sequence, 5005, "abort uses SND.NXT");
        } else if termination == 2 {
            packet(&mut stack, peer, 1000, 0, 0x04, 0, &[], 5);
            assert!(
                matches!(stack.poll_tcp_passive_stream(5), PassiveTcpStreamProgress::Reset(p) if p == peer)
            );
        } else {
            let mut sibling_sequence = 1000;
            let mut next_activity = 100;
            for attempt in 1..=RETRIES {
                let deadline = op(&stack).deadline;
                while next_activity < deadline {
                    packet(
                        &mut stack,
                        sibling,
                        sibling_sequence,
                        5000,
                        0x18,
                        256,
                        b"s",
                        next_activity,
                    );
                    sibling_sequence += 1;
                    assert!(stack.consume_tcp_passive_stream_receive(sibling));
                    next_activity += 100;
                }
                if attempt == RETRIES {
                    assert!(
                        matches!(stack.poll_tcp_passive_stream(deadline), PassiveTcpStreamProgress::Failed(p) if p == peer)
                    );
                } else {
                    stack.poll_tcp_passive_stream(deadline);
                    if attempt == 1 {
                        assert_eq!(last_tcp(&stack).sequence, 5000);
                        assert_eq!(
                            last_tcp(&stack).payload,
                            b"abc",
                            "later publications have not yet aged one RTO"
                        );
                    } else {
                        assert_eq!(last_tcp(&stack).sequence, 5001);
                        assert_eq!(
                            last_tcp(&stack).payload,
                            b"bcde",
                            "aged prefix may repacketize"
                        );
                    }
                    window(&mut stack, peer, 5000 + attempt as u32, 5, deadline + 1);
                    assert_eq!(op(&stack).attempts, attempt + 1);
                }
            }
        }
        assert!(stack.stream_slot(peer).is_none());
        assert!(stack.stream_slot(sibling).is_some());
        stack.device.fail_transmit = false;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 800));
        let reused = op(&stack);
        assert_eq!(reused.send_flight, 0);
        assert_eq!(reused.send_len, 0);
        assert_eq!(reused.retry_prefix, 0);
        assert!(!reused.send_rtt_eligible);
        assert!(reused.send.iter().all(|byte| *byte == 0));
        stack.cancel_tcp_passive_stream(peer);
        stack.cancel_tcp_passive_stream(sibling);
        assert_eq!(stack.passive_owner_count(OWNER), 0);
    }
}

#[test]
fn publication_subtracts_outstanding_bytes_from_congestion_limit() {
    let (mut stack, peer) = connected();
    window(&mut stack, peer, 5000, 3, 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 2));
    // Numeric admission oracle independent of the still-incomplete congestion
    // algorithm: even a smaller-than-current-policy cwnd must cap publication.
    stack.passive_streams[0].as_mut().unwrap().congestion_window = 4;
    window(&mut stack, peer, 5000, 6, 3);
    stack.poll_tcp_passive_stream(3);
    assert_eq!(last_tcp(&stack).sequence, 5003);
    assert_eq!(last_tcp(&stack).payload, b"d");
    assert_eq!(op(&stack).send_flight, 4);
    let sent = stack.device.outgoing.len();
    stack.poll_tcp_passive_stream(4);
    assert_eq!(stack.device.outgoing.len(), sent);
    assert_eq!(op(&stack).deadline, 102);
}

#[test]
fn oldest_timer_cannot_retransmit_a_later_publication_early_across_wrap() {
    for initial in [5000_u32, u32::MAX - 2] {
        let mut stack = stack();
        let mut peer = peer(40000);
        peer.local_sequence = initial;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        window(&mut stack, peer, initial, 3, 1);
        assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 2));
        window(&mut stack, peer, initial, 5, 101);
        stack.poll_tcp_passive_stream(101);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(3));
        assert_eq!(last_tcp(&stack).payload, b"de");
        assert_eq!(
            op(&stack).deadline,
            102,
            "appending cannot defer oldest loss"
        );
        stack.poll_tcp_passive_stream(102);
        assert_eq!(last_tcp(&stack).sequence, initial);
        assert_eq!(
            last_tcp(&stack).payload,
            b"abc",
            "new bytes are only one tick old"
        );
        assert_eq!(
            op(&stack).send_flight,
            5,
            "younger bytes retain ACK authority"
        );
        let sent = stack.device.outgoing.len();
        stack.poll_tcp_passive_stream(301);
        assert_eq!(stack.device.outgoing.len(), sent);
        stack.poll_tcp_passive_stream(302);
        assert_eq!(
            last_tcp(&stack).payload,
            b"abcde",
            "all bytes now aged a backed-off RTO"
        );
        assert_eq!(
            op(&stack).send_flight,
            5,
            "unsent tail cannot enter retries"
        );
        window(&mut stack, peer, initial.wrapping_add(5), 5, 303);
        stack.poll_tcp_passive_stream(303);
        assert_eq!(last_tcp(&stack).sequence, initial.wrapping_add(5));
        assert_eq!(last_tcp(&stack).payload, b"f");
        window(&mut stack, peer, initial.wrapping_add(6), 5, 304);
        assert!(stack.consume_tcp_passive_stream_send(peer));
        assert_eq!(op(&stack).retry_prefix, 0);
    }
}

#[test]
fn partial_ack_timer_restart_captures_only_bytes_already_published() {
    let (mut stack, peer) = two_segments(5000);
    window(&mut stack, peer, 5001, 5, 101);
    assert_eq!(op(&stack).send_flight, 4);
    assert_eq!(op(&stack).deadline, 201);
    // Publish the final queued byte one tick before the restarted timer. It
    // retains ACK authority but must not join this timer's retransmission.
    stack.poll_tcp_passive_stream(200);
    assert_eq!(last_tcp(&stack).sequence, 5005);
    assert_eq!(last_tcp(&stack).payload, b"f");
    stack.poll_tcp_passive_stream(201);
    assert_eq!(last_tcp(&stack).sequence, 5001);
    assert_eq!(last_tcp(&stack).payload, b"bcde");
    assert_eq!(op(&stack).send_flight, 5);
    window(&mut stack, peer, 5006, 5, 202);
    assert!(stack.consume_tcp_passive_stream_send(peer));
    assert_eq!(op(&stack).retry_prefix, 0);
}

#[test]
fn persist_ack_can_retire_retry_prefix_before_younger_bytes_and_reopen_safely() {
    let (mut stack, peer) = two_segments(5000);
    window(&mut stack, peer, 5000, 0, 4);
    stack.poll_tcp_passive_stream(104);
    assert_eq!(last_tcp(&stack).payload, b"a");
    window(&mut stack, peer, 5003, 0, 105);
    assert_eq!(
        op(&stack).send_flight,
        2,
        "younger bytes retain ACK authority"
    );
    assert_eq!(
        op(&stack).retry_prefix,
        0,
        "old captured prefix retired during persist"
    );
    window(&mut stack, peer, 5003, 2, 106);
    assert_eq!(op(&stack).deadline, 206);
    let sent = stack.device.outgoing.len();
    stack.poll_tcp_passive_stream(205);
    assert_eq!(stack.device.outgoing.len(), sent);
    stack.poll_tcp_passive_stream(206);
    assert_eq!(last_tcp(&stack).sequence, 5003);
    assert_eq!(
        last_tcp(&stack).payload,
        b"de",
        "resumed timer captures remaining bytes"
    );
    window(&mut stack, peer, 5005, 2, 207);
    stack.poll_tcp_passive_stream(207);
    assert_eq!(last_tcp(&stack).payload, b"f");
    window(&mut stack, peer, 5006, 2, 208);
    assert!(stack.consume_tcp_passive_stream_send(peer));
    assert_eq!(op(&stack).retry_prefix, 0);
}

#[test]
fn fast_retransmit_counts_only_duplicate_acks_and_deflates_on_progress() {
    let (mut stack, peer) = connected();
    window(&mut stack, peer, 5000, 128, 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"abcdef", 2));
    let sent = stack.device.outgoing.len();
    for (ack, credit) in [
        (5000, 128),
        (5000, 127),
        (5000, 127),
        (6000, 127),
        (5000, 127),
    ] {
        window(&mut stack, peer, ack, credit, 3);
    }
    assert_eq!(stack.device.outgoing.len(), sent);
    window(&mut stack, peer, 5000, 127, 4);
    assert_eq!(last_tcp(&stack).payload, b"abcdef");
    assert_eq!(stack.device.outgoing.len(), sent + 1);
    assert_eq!(op(&stack).congestion_window, 5 * 128);
    assert_eq!(op(&stack).deadline, 104);
    window(&mut stack, peer, 5000, 127, 5);
    assert_eq!(op(&stack).congestion_window, 6 * 128);
    assert_eq!(stack.device.outgoing.len(), sent + 1);
    window(&mut stack, peer, 5002, 127, 6);
    assert_eq!(op(&stack).congestion_window, 2 * 128);
    assert!(!op(&stack).recovering);
    assert_eq!(op(&stack).attempts, 2);
    stack.poll_tcp_passive_stream(106);
    assert_eq!(last_tcp(&stack).payload, b"cdef");
    assert_eq!(op(&stack).congestion_window, 128);
    assert!(matches!(
        stack.poll_tcp_passive_stream(306),
        PassiveTcpStreamProgress::Failed(_)
    ));
    assert_eq!(stack.passive_owner_count(OWNER), 0);
}

#[test]
fn idle_restart_and_failed_fast_retransmit_clear_history() {
    let (mut stack, peer) = connected();
    window(&mut stack, peer, 5000, 128, 1);
    assert!(stack.start_tcp_passive_stream_send(peer, b"abc", 2));
    window(&mut stack, peer, 5003, 128, 3);
    assert!(stack.consume_tcp_passive_stream_send(peer));
    assert_eq!(op(&stack).congestion_window, 384);
    assert!(stack.start_tcp_passive_stream_send(peer, b"def", 103));
    assert_eq!(op(&stack).congestion_window, 256);
    stack.device.fail_transmit = true;
    for _ in 0..3 {
        window(&mut stack, peer, 5003, 128, 104);
    }
    assert!(matches!(
        stack.poll_tcp_passive_stream(104),
        PassiveTcpStreamProgress::Failed(_)
    ));
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 105));
    assert_eq!(op(&stack).duplicate_acks, 0);
    assert!(!op(&stack).recovering);
}
