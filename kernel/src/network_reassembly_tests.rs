use super::*;

#[test]
fn fin_after_duplicate_prefix_and_fin_before_gap_close_are_not_lost() {
    for initial in [1000, u32::MAX - 2] {
        let mut stack = stack();
        let mut peer = peer(40000);
        peer.remote_sequence = initial;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        packet(&mut stack, peer, initial, 5000, 0x18, 256, b"abc", 1);
        assert!(stack.consume_tcp_passive_stream_receive(peer));
        packet(&mut stack, peer, initial, 5000, 0x19, 256, b"abc", 2);
        assert_eq!(op(&stack).remote_sequence, initial.wrapping_add(4));
        assert!(op(&stack).peer_fin);
        assert_eq!(op(&stack).stream_received_bytes, 3);
    }
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1003, 5000, 0x11, 256, &[], 1);
    assert_eq!(op(&stack).remote_sequence, 1000);
    assert!(!op(&stack).peer_fin);
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, b"abc", 2);
    assert_eq!(op(&stack).remote_sequence, 1004);
    assert!(!op(&stack).peer_fin);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert!(op(&stack).peer_fin);
    assert_eq!(op(&stack).receive_len, 0);
    assert_eq!(op(&stack).stream_received_bytes, 3);
}

#[test]
fn old_prefix_retransmission_delivers_only_new_suffix_across_wrap() {
    for initial in [1000, u32::MAX - 2] {
        let mut stack = stack();
        let mut peer = peer(40000);
        peer.remote_sequence = initial;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        packet(&mut stack, peer, initial, 5000, 0x18, 256, b"abc", 1);
        assert!(stack.consume_tcp_passive_stream_receive(peer));
        packet(&mut stack, peer, initial, 5000, 0x19, 256, b"XXXdef", 2);
        assert_eq!(&op(&stack).receive[..3], b"def");
        assert_eq!(op(&stack).remote_sequence, initial.wrapping_add(7));
        assert_eq!(op(&stack).stream_received_bytes, 6);
        assert!(op(&stack).peer_fin);
        packet(&mut stack, peer, initial, 5000, 0x19, 256, b"XXXdef", 3);
        assert_eq!(op(&stack).stream_received_bytes, 6);
        assert!(stack.consume_tcp_passive_stream_receive(peer));
        assert_eq!(op(&stack).receive_len, 0);
        stack.cancel_tcp_passive_stream(peer);
        assert!(stack.passive_streams.iter().all(Option::is_none));
    }
}

#[test]
fn merging_deferred_overlaps_retains_first_bytes_and_fin() {
    for initial in [1000_u32, u32::MAX - 4] {
        let mut stack = stack();
        let mut peer = peer(40000);
        peer.remote_sequence = initial;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        packet(
            &mut stack,
            peer,
            initial.wrapping_add(5),
            5000,
            0x18,
            256,
            b"FIRST",
            1,
        );
        packet(
            &mut stack,
            peer,
            initial.wrapping_add(3),
            5000,
            0x19,
            256,
            b"34xxxxxTAIL",
            2,
        );
        assert_eq!(op(&stack).remote_sequence, initial);
        packet(&mut stack, peer, initial, 5000, 0x18, 256, b"012", 3);
        assert_eq!(&op(&stack).receive[..3], b"012");
        assert_eq!(op(&stack).remote_sequence, initial.wrapping_add(15));
        assert!(!op(&stack).peer_fin, "EOF follows queued bytes");
        assert!(stack.consume_tcp_passive_stream_receive(peer));
        assert_eq!(&op(&stack).receive[..11], b"34FIRSTTAIL");
        assert!(op(&stack).peer_fin);
        assert_eq!(op(&stack).stream_received_bytes, 14);
    }
}

#[test]
fn oversized_valid_segment_fills_bounded_window_without_reset_or_early_fin() {
    let (mut stack, peer) = connected();
    let payload: std::vec::Vec<u8> = (0..300).map(|n| n as u8).collect();
    packet(&mut stack, peer, 1000, 5000, 0x19, 256, &payload, 1);
    assert!(!op(&stack).failed);
    assert!(!op(&stack).peer_fin);
    assert_eq!(op(&stack).remote_sequence, 1256);
    assert_eq!(last_tcp(&stack).window, 0);
    assert_eq!(&op(&stack).receive[..], &payload[..128]);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert_eq!(&op(&stack).receive[..], &payload[128..256]);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    // The unacknowledged suffix and its original FIN remain the peer's work.
    packet(&mut stack, peer, 1256, 5000, 0x19, 256, &payload[256..], 2);
    assert_eq!(&op(&stack).receive[..44], &payload[256..]);
    assert_eq!(op(&stack).remote_sequence, 1301);
    assert!(op(&stack).peer_fin);
    assert_eq!(op(&stack).stream_received_bytes, 300);
    assert_eq!(stack.tcp_max_buffered, 256);
}

#[test]
fn disjoint_and_over_capacity_merge_cannot_evict_held_bytes() {
    let (mut stack, peer) = connected();
    packet(&mut stack, peer, 1120, 5000, 0x18, 256, &[b'a'; 128], 1);
    assert_eq!(op(&stack).deferred.len(), 128);
    packet(&mut stack, peer, 1001, 5000, 0x18, 256, b"gap", 2);
    packet(&mut stack, peer, 1119, 5000, 0x18, 256, b"XX", 3);
    assert_eq!(op(&stack).deferred.len(), 128);
    assert_eq!(op(&stack).stream_received_bytes, 128);
    assert_eq!(op(&stack).remote_sequence, 1000);
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, &[b'b'; 128], 4);
    assert_eq!(op(&stack).remote_sequence, 1248);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert_eq!(&op(&stack).receive[..], &[b'a'; 128]);
    stack.cancel_tcp_passive_stream(peer);
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 5));
    assert!(op(&stack).deferred.is_empty());
    assert_eq!(op(&stack).receive_len, 0);
}

#[test]
fn sparse_intervals_keep_first_bytes_fin_and_advertised_right_edge_across_wrap() {
    for initial in [1000_u32, u32::MAX - 6] {
        let mut stack = stack();
        let mut peer = peer(40000);
        peer.remote_sequence = initial;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        let edge = initial.wrapping_add(256);
        for (offset, bytes, flags, tick) in [
            (8, &b"ij"[..], 0x18, 1),
            (4, &b"ef"[..], 0x18, 2),
            (12, &b"mn"[..], 0x19, 3),
            (2, &b"cdXXghYYklZZ"[..], 0x18, 4),
        ] {
            packet(
                &mut stack,
                peer,
                initial.wrapping_add(offset),
                5000,
                flags,
                256,
                bytes,
                tick,
            );
            assert_eq!(op(&stack).remote_sequence, initial);
            let ack = last_tcp(&stack);
            assert_eq!(ack.acknowledgment.wrapping_add(u32::from(ack.window)), edge);
            assert!(!op(&stack).peer_fin);
        }
        packet(&mut stack, peer, initial, 5000, 0x18, 256, b"ab", 5);
        assert_eq!(op(&stack).remote_sequence, initial.wrapping_add(15));
        assert_eq!(&op(&stack).receive[..2], b"ab");
        assert!(!op(&stack).peer_fin);
        let ack = last_tcp(&stack);
        assert_eq!(ack.acknowledgment.wrapping_add(u32::from(ack.window)), edge);
        assert!(stack.consume_tcp_passive_stream_receive(peer));
        assert_eq!(op(&stack).receive_len, 12);
        assert_eq!(&op(&stack).receive[..12], b"cdefghijklmn");
        assert!(op(&stack).peer_fin);
        assert_eq!(op(&stack).stream_received_bytes, 14);
        assert!(stack.consume_tcp_passive_stream_receive(peer));
        assert_eq!(op(&stack).receive_len, 0);
        assert!(op(&stack).deferred.is_empty());
    }
}

#[test]
fn singleton_interval_exhaustion_recovers_by_consumption_without_eviction() {
    for initial in [1000_u32, u32::MAX - 127] {
        let mut stack = stack();
        let mut peer = peer(40000);
        peer.remote_sequence = initial;
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        let expected: std::vec::Vec<u8> = (0..256).map(|n| n as u8).collect();
        let mut retry = expected.clone();
        for offset in (1..256).step_by(2) {
            packet(
                &mut stack,
                peer,
                initial.wrapping_add(offset as u32),
                5000,
                0x18,
                256,
                &expected[offset..offset + 1],
                offset as u64,
            );
            retry[offset] ^= 0xff;
            let ack = last_tcp(&stack);
            assert_eq!(ack.acknowledgment, initial);
            assert_eq!(ack.window, 256);
        }
        assert_eq!(op(&stack).deferred.len(), 128);
        packet(
            &mut stack,
            peer,
            initial.wrapping_add(2),
            5000,
            0x18,
            256,
            b"X",
            256,
        );
        assert_eq!(op(&stack).deferred.len(), 128);
        assert_eq!(op(&stack).stream_received_bytes, 128);
        let mut delivered = std::vec::Vec::new();
        for round in 0..130 {
            packet(
                &mut stack,
                peer,
                initial,
                5000,
                0x19,
                256,
                &retry,
                300 + round,
            );
            while op(&stack).receive_len != 0 {
                let operation = op(&stack);
                delivered.extend_from_slice(&operation.receive[..operation.receive_len]);
                assert!(delivered.len() <= 256, "duplicate delivery");
                assert!(stack.consume_tcp_passive_stream_receive(peer));
            }
            if delivered.len() == 256 {
                break;
            }
        }
        assert_eq!(delivered, expected);
        assert_eq!(op(&stack).stream_received_bytes, 256);
        assert!(op(&stack).deferred.is_empty());
        assert_eq!(op(&stack).remote_sequence, initial.wrapping_add(257));
        assert!(op(&stack).peer_fin);
        assert!(stack.tcp_max_buffered <= 256);
    }
}

#[test]
fn sparse_queue_cancellation_reuse_and_reset_leave_sibling_intact() {
    let (mut stack, first) = connected();
    let second = peer(40001);
    assert!(stack.start_tcp_passive_stream(second, EarlyStreamData::empty(), OWNER, 0));
    for (offset, bytes) in [(2, &b"cd"[..]), (6, &b"gh"[..])] {
        packet(&mut stack, first, 1000 + offset, 5000, 0x18, 256, bytes, 1);
        packet(&mut stack, second, 1000 + offset, 5000, 0x18, 256, bytes, 1);
    }
    packet(&mut stack, first, 1008, 5000, 0x11, 256, &[], 2);
    stack.cancel_tcp_passive_stream(first);
    assert!(stack.stream_slot(first).is_none());
    assert!(stack.start_tcp_passive_stream(first, EarlyStreamData::empty(), OWNER, 3));
    let reused = stack.passive_streams[stack.stream_slot(first).unwrap()].unwrap();
    assert!(reused.deferred.is_empty());
    assert_eq!(reused.deferred.fin_sequence(), None);
    assert_eq!(reused.receive_len, 0);
    packet(&mut stack, first, 1003, 5000, 0x19, 256, b"xy", 4);
    assert_eq!(op(&stack).deferred.len(), 2);
    assert_eq!(op(&stack).deferred.fin_sequence(), Some(1005));
    packet(&mut stack, first, 1003, 0, 0x04, 0, &[], 4);
    assert!(
        !op(&stack).reset,
        "guessed reset cannot release sparse queue owner"
    );
    packet(&mut stack, first, 1000, 0, 0x04, 0, &[], 5);
    assert!(
        matches!(stack.poll_tcp_passive_stream(5), PassiveTcpStreamProgress::Reset(p) if p == first)
    );
    assert!(stack.stream_slot(first).is_none());
    packet(&mut stack, second, 1000, 5000, 0x19, 256, b"abXXefYY", 6);
    let index = stack.stream_slot(second).unwrap();
    let operation = stack.passive_streams[index].unwrap();
    assert_eq!(&operation.receive[..2], b"ab");
    assert_eq!(operation.remote_sequence, 1009);
    assert!(stack.consume_tcp_passive_stream_receive(second));
    let operation = stack.passive_streams[index].unwrap();
    assert_eq!(&operation.receive[..6], b"cdefgh");
    assert!(operation.peer_fin);
    assert!(stack.consume_tcp_passive_stream_receive(second));
    stack.cancel_tcp_passive_stream(second);
    assert!(stack.passive_streams.iter().all(Option::is_none));
    assert!(stack.start_tcp_passive_stream(first, EarlyStreamData::empty(), OWNER, 7));
    assert!(op(&stack).deferred.is_empty());
    assert_eq!(op(&stack).deferred.fin_sequence(), None);
}
