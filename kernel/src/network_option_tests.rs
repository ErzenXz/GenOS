use super::*;

fn wire_checksum(bytes: &[u8]) -> u16 {
    let mut sum = 0u32;
    for pair in bytes.chunks(2) {
        sum += (u32::from(pair[0]) << 8) | u32::from(*pair.get(1).unwrap_or(&0));
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

pub(in super::super) fn with_options(
    mut frame: std::vec::Vec<u8>,
    options: &[u8],
) -> std::vec::Vec<u8> {
    assert!(options.len() <= 40 && options.len().is_multiple_of(4));
    const IP: usize = 14;
    const TCP: usize = IP + 20;
    let old = usize::from(frame[TCP + 12] >> 4) * 4;
    frame.splice(TCP + 20..TCP + old, options.iter().copied());
    frame[TCP + 12] = ((20 + options.len()) / 4) as u8 * 16;
    let ip_length = (frame.len() - IP) as u16;
    frame[IP + 2..IP + 4].copy_from_slice(&ip_length.to_be_bytes());
    frame[IP + 10..IP + 12].fill(0);
    let checksum = wire_checksum(&frame[IP..TCP]);
    frame[IP + 10..IP + 12].copy_from_slice(&checksum.to_be_bytes());
    frame[TCP + 16..TCP + 18].fill(0);
    let mut pseudo = std::vec::Vec::new();
    pseudo.extend_from_slice(&frame[IP + 12..IP + 20]);
    pseudo.extend_from_slice(&[0, 6]);
    pseudo.extend_from_slice(&((frame.len() - TCP) as u16).to_be_bytes());
    pseudo.extend_from_slice(&frame[TCP..]);
    let checksum = wire_checksum(&pseudo);
    frame[TCP + 16..TCP + 18].copy_from_slice(&checksum.to_be_bytes());
    // Invalid-option cases must fail for their option contents, not checksums.
    let ip = parse_ipv4_frame(&frame).unwrap();
    assert!(net::transport_checksum_valid(
        ip.source,
        ip.destination,
        6,
        ip.payload
    ));
    frame
}

#[test]
fn valid_unaligned_options_preserve_passive_data_fin_and_reuse() {
    let (mut stack, peer) = connected();
    let options = [254, 3, 0xaa, 2, 4, 0x05, 0xb4, 1];
    let frame = with_options(
        wire_frame(&stack, peer, 1000, 5000, 0x18, 37, b"abc"),
        &options,
    );
    stack.device.incoming.push_back(frame);
    stack.pump_passive_rx(1);
    assert_eq!(&op(&stack).receive[..op(&stack).receive_len], b"abc");
    assert_eq!(op(&stack).peer_window, 37);
    assert_eq!(last_tcp(&stack).acknowledgment, 1003);
    assert!(stack.consume_tcp_passive_stream_receive(peer));
    let frame = with_options(
        wire_frame(&stack, peer, 1003, 5000, 0x11, 37, &[]),
        &options,
    );
    stack.device.incoming.push_back(frame);
    stack.pump_passive_rx(2);
    assert!(op(&stack).peer_fin);
    assert_eq!(last_tcp(&stack).acknowledgment, 1004);
    stack.cancel_tcp_passive_stream(peer);
    assert!(stack.passive_streams.iter().all(Option::is_none));
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 3));
    assert_eq!(op(&stack).receive_len, 0);
    assert!(!op(&stack).peer_fin);
    assert!(stack.rx.owner == PacketOwner::Free);
    stack.cancel_tcp_passive_stream(peer);
}

#[test]
fn malformed_option_frames_cannot_ack_send_change_window_or_receive() {
    let (mut stack, peer) = connected();
    assert!(stack.start_tcp_passive_stream_send(peer, b"send", 1));
    let before = op(&stack);
    let sent = stack.device.outgoing.len();
    for (index, options) in [
        [254, 0, 0, 0],
        [254, 1, 0, 0],
        [254, 5, 0, 0],
        [1, 1, 1, 254],
        [2, 3, 0, 0],
        [0, 1, 0, 0],
    ]
    .iter()
    .enumerate()
    {
        let frame = with_options(
            wire_frame(&stack, peer, 1000, 5004, 0x19, 0, b"evil"),
            options,
        );
        stack.device.incoming.push_back(frame);
        stack.pump_passive_rx(index as u64 + 2);
        let after = op(&stack);
        assert_eq!(after.remote_sequence, before.remote_sequence);
        assert_eq!(after.local_sequence, before.local_sequence);
        assert_eq!(after.peer_window, before.peer_window);
        assert_eq!(after.receive_len, 0);
        assert_eq!(after.send_len, before.send_len);
        assert_eq!(after.send_flight, before.send_flight);
        assert_eq!(after.deadline, before.deadline);
        assert_eq!(after.rto_ticks, before.rto_ticks);
        assert_eq!(after.attempts, before.attempts);
        assert!(!after.peer_fin && !after.failed && !after.reset);
        assert_eq!(stack.device.outgoing.len(), sent);
        assert!(stack.rx.owner == PacketOwner::Free);
    }
    stack.cancel_tcp_passive_stream(peer);
    assert!(stack.passive_streams.iter().all(Option::is_none));
    assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 10));
    packet(&mut stack, peer, 1000, 5000, 0x18, 128, b"fresh", 11);
    assert_eq!(&op(&stack).receive[..op(&stack).receive_len], b"fresh");
    stack.cancel_tcp_passive_stream(peer);
}

#[test]
fn active_reply_and_compatibility_decoders_validate_wire_options() {
    let mut stack = stack();
    let peer = peer(40000);
    let good_options = [1, 2, 4, 0x05, 0xb4, 254, 2, 0];
    for options in [
        good_options.as_slice(),
        &[254, 0, 0, 0],
        &[2, 3, 0, 0],
        &[1, 1, 1, 254],
    ] {
        let frame = with_options(
            wire_frame(&stack, peer, 1000, 5000, 0x18, 128, b"reply"),
            options,
        );
        stack.rx.bytes[..frame.len()].copy_from_slice(&frame);
        stack.rx.len = frame.len();
        stack.rx.owner = PacketOwner::Stack;
        let decoded =
            stack.decode_tcp_reply(peer.target.to_be_bytes(), peer.remote_port, peer.local_port);
        assert_eq!(decoded.is_some(), options == good_options);
        if let Some(decoded) = decoded {
            assert_eq!(&decoded.payload[..decoded.len], b"reply");
        }
        stack.rx.owner = PacketOwner::Free;
        stack.device.incoming.push_back(frame);
        let decoded = stack.poll_tcp(peer.target.to_be_bytes(), peer.remote_port, peer.local_port);
        assert_eq!(decoded.is_some(), options == good_options);
        if let Some(decoded) = decoded {
            assert_eq!(&decoded.payload[..decoded.len], b"reply");
        }
        assert!(stack.rx.owner == PacketOwner::Free);
    }
}

#[test]
fn syn_mss_limits_passive_publications_retries_and_nonzero_shrink() {
    let mut stack = stack();
    let peer = peer(40000);
    let frame = with_options(
        wire_frame(&stack, peer, 999, 0, 2, 256, &[]),
        &[2, 4, 0, 16],
    );
    stack.device.incoming.push_back(frame);
    let PassiveTcpProgress::Syn(syn) = stack.poll_tcp_passive(0) else {
        panic!()
    };
    assert!(stack.start_tcp_passive(syn, OWNER, 0));
    let syn_ack = last_tcp(&stack);
    assert_eq!(syn_ack.maximum_segment_size, Some(1400));
    let first = syn_ack.sequence.wrapping_add(1);
    packet(&mut stack, peer, 1000, first, 0x10, 256, &[], 1);
    let PassiveTcpProgress::Established(peer, early) = stack.poll_tcp_passive(1) else {
        panic!()
    };
    assert!(stack.start_tcp_passive_stream(peer, early, OWNER, 1));
    let data = core::array::from_fn::<_, 128, _>(|i| i as u8);
    assert!(stack.start_tcp_passive_stream_send(peer, &data, 2));
    assert_eq!(last_tcp(&stack).payload, &data[..16]);
    assert_eq!(
        parse_ipv4_frame(stack.device.outgoing.last().unwrap())
            .unwrap()
            .payload[12],
        0x50
    );
    stack.poll_tcp_passive_stream(3);
    assert_eq!(last_tcp(&stack).payload, &data[16..32]);
    assert_eq!(op(&stack).send_flight, 32);
    assert!(!stack.start_tcp_passive_stream_send(peer, b"more", 4));
    packet(&mut stack, peer, 1000, first, 0x10, 7, &[], 5);
    stack.poll_tcp_passive_stream(102);
    assert_eq!(last_tcp(&stack).payload, &data[..7]);
    assert_eq!(op(&stack).congestion_window, 16);
    assert_eq!(op(&stack).slow_start_threshold, 32);
    packet(&mut stack, peer, 1000, first + 33, 0x10, 256, &[], 103);
    assert_eq!(op(&stack).send_flight, 32);
    packet(&mut stack, peer, 1000, first + 32, 0x10, 256, &[], 104);
    for i in 2..8 {
        let tick = 104 + i as u64;
        stack.poll_tcp_passive_stream(tick);
        assert_eq!(last_tcp(&stack).payload, &data[16 * i..16 * (i + 1)]);
        packet(
            &mut stack,
            peer,
            1000,
            first + 16 * (i as u32 + 1),
            0x10,
            256,
            &[],
            tick,
        );
    }
    assert!(stack.consume_tcp_passive_stream_send(peer));
    stack.cancel_tcp_passive_stream(peer);
    assert_eq!(stack.passive_owner_count(OWNER), 0);
}
