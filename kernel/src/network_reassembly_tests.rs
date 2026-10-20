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
    let held = op(&stack).deferred.unwrap();
    packet(&mut stack, peer, 1001, 5000, 0x18, 256, b"gap", 2);
    packet(&mut stack, peer, 1119, 5000, 0x18, 256, b"XX", 3);
    let after = op(&stack).deferred.unwrap();
    assert_eq!(after.sequence, held.sequence);
    assert_eq!(after.bytes, held.bytes);
    assert_eq!(op(&stack).stream_received_bytes, 128);
    assert_eq!(op(&stack).remote_sequence, 1000);
    // Gap closure keeps the full original deferred slot, rather than letting
    // its overlap consume capacity or replace the already accepted bytes.
    packet(&mut stack, peer, 1000, 5000, 0x18, 256, &[b'b'; 128], 4);
    assert_eq!(op(&stack).remote_sequence, 1248);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    assert_eq!(&op(&stack).receive[..], &[b'a'; 128]);
    stack.cancel_tcp_passive_stream(peer);
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 5));
    assert!(op(&stack).deferred.is_none());
    assert_eq!(op(&stack).receive_len, 0);
}
