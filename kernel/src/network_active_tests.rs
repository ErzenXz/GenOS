//! Bounded active-client admission regressions through the production wire paths.
use super::*;

const TARGET: [u8; 4] = [10, 0, 0, 2];
const REMOTE_PORT: u16 = 9001;
const REMOTE_SEQ: u32 = 1000;
const REQUEST: &[u8] = b"query";

fn stack() -> NetworkStack {
    let mut stack = NetworkStack::new();
    stack.available = true;
    stack.address = [10, 0, 0, 1];
    stack.subnet = [255, 255, 255, 0];
    stack
}

fn arp(stack: &NetworkStack) -> std::vec::Vec<u8> {
    let mut frame = std::vec![0; 42];
    frame[..6].copy_from_slice(&stack.device.mac());
    frame[6..12].copy_from_slice(&[2; 6]);
    frame[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
    frame[14..16].copy_from_slice(&1u16.to_be_bytes());
    frame[16..18].copy_from_slice(&0x0800u16.to_be_bytes());
    frame[18..22].copy_from_slice(&[6, 4, 0, 2]);
    frame[22..28].copy_from_slice(&[2; 6]);
    frame[28..32].copy_from_slice(&TARGET);
    frame[32..38].copy_from_slice(&stack.device.mac());
    frame[38..42].copy_from_slice(&stack.address);
    frame
}

fn frame(
    stack: &NetworkStack,
    port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    payload: &[u8],
) -> std::vec::Vec<u8> {
    let mut sender = self::stack();
    sender.address = TARGET;
    sender
        .send_tcp_with_window(
            stack.device.mac(),
            stack.address,
            REMOTE_PORT,
            port,
            seq,
            ack,
            flags,
            payload,
            256,
        )
        .unwrap();
    sender.device.outgoing.pop().unwrap()
}

fn inject(
    stack: &mut NetworkStack,
    seq: u32,
    ack: u32,
    flags: u8,
    payload: &[u8],
    tick: u64,
) -> AsyncTcpProgress {
    let port = stack.async_tcp.unwrap().local_port;
    stack
        .device
        .incoming
        .push_back(frame(stack, port, seq, ack, flags, payload));
    stack.poll_tcp_async(tick)
}

fn syn() -> NetworkStack {
    let mut stack = stack();
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 0));
    stack.device.incoming.push_back(arp(&stack));
    assert!(matches!(stack.poll_tcp_async(0), AsyncTcpProgress::Pending));
    assert!(matches!(
        stack.async_tcp.unwrap().phase,
        AsyncTcpPhase::Syn { .. }
    ));
    stack
}

fn connected() -> (NetworkStack, u32) {
    let mut stack = syn();
    let initial = stack.async_tcp.unwrap().initial_seq;
    assert!(matches!(
        inject(
            &mut stack,
            REMOTE_SEQ - 1,
            initial.wrapping_add(1),
            0x12,
            &[],
            1
        ),
        AsyncTcpProgress::Pending
    ));
    let AsyncTcpPhase::Response {
        local_seq,
        remote_seq,
        ..
    } = stack.async_tcp.unwrap().phase
    else {
        panic!("handshake did not establish");
    };
    assert_eq!(remote_seq, REMOTE_SEQ);
    (stack, local_seq)
}

fn assert_empty_response(stack: &NetworkStack, deadline: u64) {
    let operation = stack.async_tcp.unwrap();
    assert_eq!(operation.deadline, deadline);
    let AsyncTcpPhase::Response {
        remote_seq, len, ..
    } = operation.phase
    else {
        panic!("response phase lost");
    };
    assert_eq!(remote_seq, REMOTE_SEQ);
    assert_eq!(len, 0);
}

fn assert_no_data_ack(stack: &NetworkStack, since: usize, limit: u32) {
    for frame in &stack.device.outgoing[since..] {
        let ip = parse_ipv4_frame(frame).unwrap();
        let tcp = parse_tcp(ip.payload).unwrap();
        assert!(
            tcp.flags & 0x10 == 0 || tcp.acknowledgment <= limit,
            "discarded bytes must not be acknowledged"
        );
    }
}

#[test]
fn async_syn_reset_requires_acknowledgment_of_this_syn() {
    let mut stack = syn();
    let operation = stack.async_tcp.unwrap();
    for (flags, ack) in [
        (0x04, 0),
        (0x14, operation.initial_seq),
        (0x14, operation.initial_seq.wrapping_add(2)),
    ] {
        assert!(matches!(
            inject(&mut stack, 77, ack, flags, &[], 1),
            AsyncTcpProgress::Pending
        ));
        assert_eq!(stack.async_tcp.unwrap().deadline, operation.deadline);
        assert_eq!(stack.async_tcp.unwrap().attempts, operation.attempts);
    }
    assert!(matches!(
        inject(
            &mut stack,
            77,
            operation.initial_seq.wrapping_add(1),
            0x14,
            b"discard",
            2
        ),
        AsyncTcpProgress::Failed
    ));
    assert!(stack.async_tcp.is_none());
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 3));
}

#[test]
fn async_synchronized_reset_requires_exact_sequence_and_bounds_challenges() {
    let (mut stack, ack) = connected();
    let deadline = stack.async_tcp.unwrap().deadline;
    let sent = stack.device.outgoing.len();
    for seq in [REMOTE_SEQ - 1, REMOTE_SEQ + 65536] {
        assert!(matches!(
            inject(&mut stack, seq, ack, 0x14, &[], 2),
            AsyncTcpProgress::Pending
        ));
        assert_empty_response(&stack, deadline);
    }
    assert_eq!(stack.device.outgoing.len(), sent);
    for _ in 0..3 {
        assert!(matches!(
            inject(&mut stack, REMOTE_SEQ + 1, ack, 0x14, &[], 3),
            AsyncTcpProgress::Pending
        ));
        assert_empty_response(&stack, deadline);
    }
    assert_eq!(stack.device.outgoing.len(), sent + 1);
    assert!(matches!(
        inject(&mut stack, REMOTE_SEQ, ack, 0x14, b"discard", 4),
        AsyncTcpProgress::Failed
    ));
    assert!(stack.async_tcp.is_none());
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 5));
}

#[test]
fn async_data_and_fin_require_ack_and_current_send_acknowledgment() {
    let (mut stack, ack) = connected();
    let deadline = stack.async_tcp.unwrap().deadline;
    for (flags, bad_ack, payload) in [
        (0x08, ack, &b"bad"[..]),
        (0x01, ack, &b""[..]),
        (0x19, ack.wrapping_add(1), &b"bad"[..]),
    ] {
        assert!(matches!(
            inject(&mut stack, REMOTE_SEQ, bad_ack, flags, payload, 2),
            AsyncTcpProgress::Pending
        ));
        assert_empty_response(&stack, deadline);
    }
    let AsyncTcpProgress::Complete { bytes, len } =
        inject(&mut stack, REMOTE_SEQ, ack, 0x19, b"good", 3)
    else {
        panic!("valid response rejected");
    };
    assert_eq!(&bytes[..len], b"good");
    assert!(stack.async_tcp.is_none());
}

#[test]
fn async_out_of_order_fin_cannot_complete_or_advance_receive_sequence() {
    let (mut stack, ack) = connected();
    let deadline = stack.async_tcp.unwrap().deadline;
    assert!(matches!(
        inject(&mut stack, REMOTE_SEQ + 4, ack, 0x11, &[], 2),
        AsyncTcpProgress::Pending
    ));
    assert_empty_response(&stack, deadline);
    let AsyncTcpProgress::Complete { bytes, len } =
        inject(&mut stack, REMOTE_SEQ, ack, 0x19, b"done", 3)
    else {
        panic!("gap repair failed");
    };
    assert_eq!(&bytes[..len], b"done");
}

#[test]
fn async_response_capacity_is_exact_and_overflow_fails_without_acknowledging_loss() {
    for len in [
        ASYNC_TCP_BUFFER_CAPACITY - 1,
        ASYNC_TCP_BUFFER_CAPACITY,
        ASYNC_TCP_BUFFER_CAPACITY + 1,
    ] {
        let (mut stack, ack) = connected();
        let sent = stack.device.outgoing.len();
        let payload = std::vec![b'x'; len];
        let result = inject(&mut stack, REMOTE_SEQ, ack, 0x19, &payload, 2);
        if len <= ASYNC_TCP_BUFFER_CAPACITY {
            let AsyncTcpProgress::Complete { bytes, len: actual } = result else {
                panic!("bounded response failed");
            };
            assert_eq!(actual, len);
            assert_eq!(&bytes[..actual], payload);
        } else {
            assert!(matches!(result, AsyncTcpProgress::Failed));
            assert_no_data_ack(&stack, sent, REMOTE_SEQ);
        }
        assert!(stack.async_tcp.is_none());
        assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 3));
    }
}

#[test]
fn async_response_transmit_failure_and_retry_exhaustion_release_operation() {
    let (mut stack, ack) = connected();
    stack.device.fail_transmit = true;
    assert!(matches!(
        inject(&mut stack, REMOTE_SEQ, ack, 0x19, b"data", 2),
        AsyncTcpProgress::Failed
    ));
    assert!(stack.async_tcp.is_none());
    stack.device.fail_transmit = false;
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 3));
    stack.cancel_socket_async();
    let (mut stack, _) = connected();
    for _ in 0..RETRIES - 1 {
        let deadline = stack.async_tcp.unwrap().deadline;
        assert!(matches!(
            stack.poll_tcp_async(deadline),
            AsyncTcpProgress::Pending
        ));
    }
    let deadline = stack.async_tcp.unwrap().deadline;
    assert!(matches!(
        stack.poll_tcp_async(deadline),
        AsyncTcpProgress::Failed
    ));
    assert!(stack.async_tcp.is_none());
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, deadline + 1));
}

#[test]
fn owned_tcp_rejects_oversize_payload_instead_of_truncating_fin_position() {
    let bytes = [0u8; 1401];
    let packet = net::TcpPacket {
        source_port: REMOTE_PORT,
        destination_port: 49152,
        sequence: REMOTE_SEQ,
        acknowledgment: 7,
        flags: 0x19,
        window: 256,
        maximum_segment_size: None,
        payload: &bytes,
    };
    assert!(TcpOwned::from_packet(packet).is_none());
    let bounded = net::TcpPacket {
        payload: &bytes[..1400],
        ..packet
    };
    assert_eq!(TcpOwned::from_packet(bounded).unwrap().len, 1400);
    // Exercise the production decoder too: this valid IPv4/TCP frame fits the
    // device MTU although the transaction's owned payload storage is smaller.
    let mut stack = stack();
    let mut sender = self::stack();
    sender.address = TARGET;
    let mut segment = std::vec![0u8; 20 + bytes.len()];
    segment[..2].copy_from_slice(&REMOTE_PORT.to_be_bytes());
    segment[2..4].copy_from_slice(&49152u16.to_be_bytes());
    segment[4..8].copy_from_slice(&REMOTE_SEQ.to_be_bytes());
    segment[12] = 5 << 4;
    segment[13] = 0x19;
    let mut pseudo = std::vec![0u8; 12 + segment.len()];
    pseudo[..4].copy_from_slice(&TARGET);
    pseudo[4..8].copy_from_slice(&stack.address);
    pseudo[9] = 6;
    pseudo[10..12].copy_from_slice(&(segment.len() as u16).to_be_bytes());
    pseudo[12..].copy_from_slice(&segment);
    let sum = net::checksum(&pseudo);
    segment[16..18].copy_from_slice(&sum.to_be_bytes());
    assert!(sender.send_ipv4(stack.device.mac(), stack.address, 6, &segment));
    stack
        .device
        .incoming
        .push_back(sender.device.outgoing.pop().unwrap());
    assert!(stack.receive_ipv4());
    assert!(stack.decode_tcp_reply(TARGET, REMOTE_PORT, 49152).is_none());
}

fn compatibility_script(payload: &[u8], invalid_fin_first: bool) -> NetworkStack {
    let mut stack = stack();
    let port = stack.next_port;
    let initial = 0x1020_3040u32 ^ u32::from(port);
    let ack = initial.wrapping_add(1 + REQUEST.len() as u32);
    stack.device.incoming.push_back(arp(&stack));
    stack.device.incoming.push_back(frame(
        &stack,
        port,
        REMOTE_SEQ - 1,
        initial.wrapping_add(1),
        0x12,
        &[],
    ));
    if invalid_fin_first {
        stack
            .device
            .incoming
            .push_back(frame(&stack, port, REMOTE_SEQ + 4, ack, 0x11, &[]));
    }
    stack
        .device
        .incoming
        .push_back(frame(&stack, port, REMOTE_SEQ, ack, 0x19, payload));
    stack
}

#[test]
fn compatibility_fin_after_gap_does_not_complete_before_contiguous_data() {
    let mut stack = compatibility_script(b"done", true);
    let mut output = [0; 4];
    assert_eq!(
        stack.tcp_exchange(TARGET, REMOTE_PORT, REQUEST, &mut output),
        Some(4)
    );
    assert_eq!(&output, b"done");
}

#[test]
fn compatibility_response_overflow_is_explicit_and_never_acknowledges_discarded_bytes() {
    for capacity in [0, 3, 4, 5] {
        let mut stack = compatibility_script(b"done", false);
        let mut output = std::vec![0; capacity];
        let result = stack.tcp_exchange(TARGET, REMOTE_PORT, REQUEST, &mut output);
        if capacity < 4 {
            assert_eq!(result, None);
            assert_no_data_ack(&stack, 1, REMOTE_SEQ);
        } else {
            assert_eq!(result, Some(4));
            assert_eq!(&output[..4], b"done");
        }
    }
}

#[test]
fn active_destination_denial_preserves_port_and_transmit_authority() {
    for target in [
        [0; 4],
        [255; 4],
        [224, 0, 0, 1],
        [239, 255, 255, 250],
        [127, 0, 0, 1],
        [10, 0, 0, 255],
    ] {
        let mut stack = stack();
        let port = stack.next_port;
        assert!(!stack.start_tcp_async(target, REMOTE_PORT, REQUEST, 0));
        assert!(stack.async_tcp.is_none());
        assert_eq!(stack.next_port, port);
        assert!(stack.device.outgoing.is_empty());
        let mut output = [0; 4];
        assert_eq!(
            stack.tcp_exchange(target, REMOTE_PORT, REQUEST, &mut output),
            None
        );
        assert_eq!(stack.next_port, port);
        assert!(stack.device.outgoing.is_empty());
    }
}

#[test]
fn async_truncated_corrupt_and_foreign_tuple_frames_cannot_mutate_response() {
    let (mut stack, ack) = connected();
    let port = stack.async_tcp.unwrap().local_port;
    let deadline = stack.async_tcp.unwrap().deadline;
    let good = frame(&stack, port, REMOTE_SEQ, ack, 0x19, b"good");
    for cut in 0..good.len() {
        stack.device.incoming.push_back(good[..cut].to_vec());
        assert!(matches!(stack.poll_tcp_async(2), AsyncTcpProgress::Pending));
        assert_empty_response(&stack, deadline);
    }
    let mut corrupt = good.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    stack.device.incoming.push_back(corrupt);
    assert!(matches!(stack.poll_tcp_async(2), AsyncTcpProgress::Pending));
    assert_empty_response(&stack, deadline);
    stack
        .device
        .incoming
        .push_back(frame(&stack, port + 1, REMOTE_SEQ, ack, 0x19, b"foreign"));
    assert!(matches!(stack.poll_tcp_async(2), AsyncTcpProgress::Pending));
    assert_empty_response(&stack, deadline);
    stack.device.incoming.push_back(good);
    let AsyncTcpProgress::Complete { bytes, len } = stack.poll_tcp_async(3) else {
        panic!("valid response rejected after invalid frames");
    };
    assert_eq!(&bytes[..len], b"good");
}

#[test]
fn async_overflow_after_partial_response_never_acknowledges_discarded_suffix() {
    let (mut stack, ack) = connected();
    let prefix = std::vec![b'a'; ASYNC_TCP_BUFFER_CAPACITY - 1];
    assert!(matches!(
        inject(&mut stack, REMOTE_SEQ, ack, 0x18, &prefix, 2),
        AsyncTcpProgress::Pending
    ));
    let next = REMOTE_SEQ + prefix.len() as u32;
    let sent = stack.device.outgoing.len();
    assert!(matches!(
        inject(&mut stack, next, ack, 0x19, b"bb", 3),
        AsyncTcpProgress::Failed
    ));
    assert_no_data_ack(&stack, sent, next);
    assert!(stack.async_tcp.is_none());
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 4));
}

#[test]
fn active_tcp_progresses_while_passive_owners_remain_continuously_live() {
    let mut stack = stack();
    let peers = [super::tests::peer(41000), super::tests::peer(41001)];
    let owners = [
        SocketOwner {
            slot: 0,
            incarnation: 1,
        },
        SocketOwner {
            slot: 1,
            incarnation: 7,
        },
    ];
    for (peer, owner) in peers.into_iter().zip(owners) {
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), owner, 0));
    }
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 0));
    // The passive pump encounters ARP before the active poll. It must retain it.
    stack.device.incoming.push_back(arp(&stack));
    stack.pump_passive_rx(0);
    assert!(!matches!(
        stack.active_rx.owner,
        crate::network_device::PacketOwner::Free
    ));
    assert!(matches!(stack.poll_tcp_async(0), AsyncTcpProgress::Pending));
    let operation = stack.async_tcp.unwrap();
    for peer in peers {
        stack.device.incoming.push_back(super::tests::wire_frame(
            &stack,
            peer,
            peer.remote_sequence,
            peer.local_sequence,
            0x18,
            256,
            b"p",
        ));
    }
    stack.device.incoming.push_back(frame(
        &stack,
        operation.local_port,
        REMOTE_SEQ - 1,
        operation.initial_seq.wrapping_add(1),
        0x12,
        &[],
    ));
    assert!(matches!(stack.poll_tcp_async(1), AsyncTcpProgress::Pending));
    let AsyncTcpPhase::Response { local_seq, .. } = stack.async_tcp.unwrap().phase else {
        panic!("active handshake failed")
    };
    for peer in peers {
        let stream = stack.passive_streams[stack.stream_slot(peer).unwrap()].unwrap();
        assert_eq!(&stream.receive[..stream.receive_len], b"p");
        assert!(stack.consume_tcp_passive_stream_receive(peer));
    }
    // Twelve consecutive scheduler advances carry useful bytes for both owners
    // before an active response byte. Alternate which receive caller goes first.
    for round in 0..12u32 {
        let tick = u64::from(round) + 2;
        for peer in peers {
            stack.device.incoming.push_back(super::tests::wire_frame(
                &stack,
                peer,
                peer.remote_sequence + round + 1,
                peer.local_sequence,
                0x18,
                256,
                &[round as u8],
            ));
        }
        stack.device.incoming.push_back(frame(
            &stack,
            operation.local_port,
            REMOTE_SEQ + round,
            local_seq,
            if round == 11 { 0x19 } else { 0x18 },
            &[round as u8],
        ));
        if round % 2 == 0 {
            stack.pump_passive_rx(tick);
        }
        let progress = stack.poll_tcp_async(tick);
        if round == 11 {
            let AsyncTcpProgress::Complete { bytes, len } = progress else {
                panic!("repeated passive service starved active completion")
            };
            assert_eq!(&bytes[..len], &(0..12u8).collect::<std::vec::Vec<_>>());
        } else {
            assert!(matches!(progress, AsyncTcpProgress::Pending));
        }
        for (peer, owner) in peers.into_iter().zip(owners) {
            let slot = stack.stream_slot(peer).unwrap();
            let stream = stack.passive_streams[slot].unwrap();
            assert_eq!(&stream.receive[..stream.receive_len], &[round as u8]);
            assert_eq!(stream.stream_received_bytes, u64::from(round) + 2);
            assert!(stack.consume_tcp_passive_stream_receive(peer));
            assert_eq!(stack.passive_owner_count(owner), 1);
        }
        assert!(stack.device.incoming.is_empty());
    }
    for (peer, owner) in peers.into_iter().zip(owners) {
        stack.cancel_tcp_passive_stream(peer);
        assert_eq!(stack.passive_owner_count(owner), 0);
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), owner, 14));
        stack.cancel_tcp_passive_stream(peer);
    }
    assert!(stack.async_tcp.is_none());
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 14));
    stack.cancel_socket_async();
    assert!(matches!(
        stack.active_rx.owner,
        crate::network_device::PacketOwner::Free
    ));
}

#[test]
fn shared_active_mailbox_is_bounded_first_arrival_and_cleared_on_cancel() {
    let mut stack = syn();
    let operation = stack.async_tcp.unwrap();
    let valid = frame(
        &stack,
        operation.local_port,
        REMOTE_SEQ - 1,
        operation.initial_seq.wrapping_add(1),
        0x12,
        &[],
    );
    let mut corrupt = valid.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    stack.device.incoming.push_back(corrupt);
    stack.pump_passive_rx(1);
    assert!(matches!(
        stack.active_rx.owner,
        crate::network_device::PacketOwner::Free
    ));
    stack.device.incoming.push_back(valid.clone());
    stack.pump_passive_rx(1);
    let saved = stack.active_rx.bytes;
    let len = stack.active_rx.len;
    stack.device.incoming.push_back(frame(
        &stack,
        operation.local_port,
        9999,
        operation.initial_seq.wrapping_add(1),
        0x12,
        &[],
    ));
    stack.pump_passive_rx(1);
    assert_eq!(stack.active_rx.len, len);
    assert_eq!(stack.active_rx.bytes, saved);
    stack.cancel_socket_async();
    assert!(matches!(
        stack.active_rx.owner,
        crate::network_device::PacketOwner::Free
    ));
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 2));
    stack.device.incoming.push_back(valid);
    assert!(matches!(stack.poll_tcp_async(2), AsyncTcpProgress::Pending));
    assert!(matches!(
        stack.async_tcp.unwrap().phase,
        AsyncTcpPhase::Resolve
    ));
    assert!(stack.stop_for_power());
    assert!(matches!(
        stack.active_rx.owner,
        crate::network_device::PacketOwner::Free
    ));
}

#[test]
fn active_and_passive_ports_never_share_wire_authority() {
    let mut stack = stack();
    let owner = SocketOwner {
        slot: 0,
        incarnation: 1,
    };
    let mut passive = super::tests::peer(REMOTE_PORT);
    passive.local_port = stack.next_port;
    assert!(stack.start_tcp_passive_stream(passive, EarlyStreamData::empty(), owner, 0));
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 0));
    let port = stack.async_tcp.unwrap().local_port;
    assert_ne!(port, passive.local_port);
    let mut collision = passive;
    collision.local_port = port;
    let sent = stack.device.outgoing.len();
    assert!(!stack.start_tcp_passive_stream(collision, EarlyStreamData::empty(), owner, 0));
    assert!(!stack.start_tcp_passive(
        PassiveTcpSyn {
            mss: PASSIVE_TCP_MSS,
            target: collision.target,
            remote_port: collision.remote_port,
            local_port: port,
            remote_sequence: 999,
            source_mac: [2; 6],
        },
        owner,
        0
    ));
    assert_eq!(stack.device.outgoing.len(), sent);
    assert_eq!(stack.passive_owner_count(owner), 1);
    stack.cancel_socket_async();
    assert!(stack.start_tcp_passive_stream(collision, EarlyStreamData::empty(), owner, 1));
    stack.cancel_tcp_passive_stream(passive);
    stack.cancel_tcp_passive_stream(collision);
    assert_eq!(stack.passive_owner_count(owner), 0);
}

#[test]
fn active_mailbox_backpressure_preserves_following_fin_without_peer_retry() {
    let (mut stack, local_seq) = connected();
    let port = stack.async_tcp.unwrap().local_port;
    stack
        .device
        .incoming
        .push_back(frame(&stack, port, REMOTE_SEQ, local_seq, 0x18, b"reply"));
    stack
        .device
        .incoming
        .push_back(frame(&stack, port, REMOTE_SEQ + 5, local_seq, 0x11, &[]));
    stack.pump_passive_rx(2);
    stack.pump_passive_rx(2);
    assert_eq!(
        stack.device.incoming.len(),
        1,
        "mailbox saturation must backpressure the NIC queue"
    );
    assert!(matches!(stack.poll_tcp_async(2), AsyncTcpProgress::Pending));
    stack.pump_passive_rx(2);
    assert!(
        matches!(stack.poll_tcp_async(2), AsyncTcpProgress::Complete { bytes, len: 5 } if &bytes[..5] == b"reply")
    );
    assert!(stack.device.incoming.is_empty());
    assert!(stack.async_tcp.is_none());
    assert!(matches!(
        stack.active_rx.owner,
        crate::network_device::PacketOwner::Free
    ));
}

#[test]
fn crossed_syn_keeps_both_sequences_and_accepts_either_completion() {
    for (flags, seq) in [(0x12, u32::MAX), (0x10, 0)] {
        let mut stack = syn();
        let op = stack.async_tcp.unwrap();
        let ack = op.initial_seq.wrapping_add(1);
        let before = stack.device.outgoing.len();
        for (sequence, flags) in [
            (u32::MAX, 2),
            (u32::MAX, 2),
            (777, 2),
            (777, 0x12),
            (1, 0x14),
        ] {
            assert!(matches!(
                inject(&mut stack, sequence, ack, flags, &[], 1),
                AsyncTcpProgress::Pending
            ));
            assert_eq!(stack.async_tcp.unwrap().deadline, op.deadline);
        }
        assert_eq!(stack.device.outgoing.len(), before + 1);
        assert!(matches!(
            stack.poll_tcp_async(op.deadline),
            AsyncTcpProgress::Pending
        ));
        for frame in &stack.device.outgoing[before..] {
            let tcp = parse_tcp(parse_ipv4_frame(frame).unwrap().payload).unwrap();
            assert_eq!(
                (tcp.flags, tcp.sequence, tcp.acknowledgment),
                (0x12, op.initial_seq, 0)
            );
        }
        assert!(matches!(
            inject(&mut stack, seq, ack, flags, &[], op.deadline + 1),
            AsyncTcpProgress::Pending
        ));
        assert!(matches!(
            stack.async_tcp.unwrap().phase,
            AsyncTcpPhase::Response { remote_seq: 0, .. }
        ));
        let tcp = parse_tcp(
            parse_ipv4_frame(stack.device.outgoing.last().unwrap())
                .unwrap()
                .payload,
        )
        .unwrap();
        assert_eq!((tcp.sequence, tcp.payload), (ack, REQUEST));
    }
}

#[test]
fn crossed_syn_reset_failure_cancel_and_exhaustion_release_client() {
    for case in 0..4 {
        let mut stack = syn();
        stack.device.fail_transmit = case == 0;
        let result = inject(&mut stack, 99, 0, 2, &[], 1);
        match case {
            0 => assert!(matches!(result, AsyncTcpProgress::Failed)),
            1 => assert!(matches!(
                inject(&mut stack, 100, 0, 4, &[], 2),
                AsyncTcpProgress::Failed
            )),
            2 => stack.cancel_socket_async(),
            _ => {
                for attempt in 1..=RETRIES {
                    let result = stack.poll_tcp_async(stack.async_tcp.unwrap().deadline);
                    assert_eq!(
                        matches!(result, AsyncTcpProgress::Failed),
                        attempt == RETRIES
                    );
                }
            }
        }
        assert!(stack.async_tcp.is_none());
        assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 1000));
        assert_eq!(stack.async_tcp.unwrap().crossed_next, None);
    }
}

#[test]
fn compatibility_crossed_open_ignores_wrong_irs() {
    let mut stack = compatibility_script(b"done", false);
    let port = stack.next_port;
    let ack = (0x1020_3040u32 ^ u32::from(port)) + 1;
    for (seq, flags) in [(REMOTE_SEQ - 1, 2), (REMOTE_SEQ, 0x12)].into_iter().rev() {
        stack
            .device
            .incoming
            .insert(1, frame(&stack, port, seq, ack, flags, &[]));
    }
    let mut output = [0; 4];
    assert_eq!(
        stack.tcp_exchange(TARGET, REMOTE_PORT, REQUEST, &mut output),
        Some(4)
    );
    assert_eq!(&output, b"done");
    let tcp = parse_tcp(parse_ipv4_frame(&stack.device.outgoing[2]).unwrap().payload).unwrap();
    assert_eq!(
        (tcp.flags, tcp.sequence, tcp.acknowledgment),
        (0x12, ack - 1, REMOTE_SEQ)
    );
}

#[test]
fn async_syn_and_data_backoff_fallback_karn_and_ack_stop() {
    let mut stack = syn();
    let initial = stack.async_tcp.unwrap().initial_seq;
    for deadline in [100, 300] {
        assert_eq!(stack.async_tcp.unwrap().deadline, deadline);
        let count = stack.device.outgoing.len();
        assert!(matches!(
            stack.poll_tcp_async(deadline - 1),
            AsyncTcpProgress::Pending
        ));
        assert_eq!(stack.device.outgoing.len(), count);
        assert!(matches!(
            stack.poll_tcp_async(deadline),
            AsyncTcpProgress::Pending
        ));
        assert_eq!(stack.device.outgoing.len(), count + 1);
    }
    assert_eq!(stack.async_tcp.unwrap().deadline, 700);
    inject(&mut stack, 999, initial + 1, 0x12, &[], 301);
    assert_eq!(stack.async_tcp.unwrap().deadline, 601);
    assert!(matches!(
        stack.poll_tcp_async(601),
        AsyncTcpProgress::Pending
    ));
    assert_eq!(stack.async_tcp.unwrap().deadline, 1201);
    let ack = initial + 1 + REQUEST.len() as u32;
    inject(&mut stack, 1000, ack, 0x10, &[], 602);
    assert_eq!(stack.async_tcp.unwrap().rtt.rto_ticks(), 600);
    let count = stack.device.outgoing.len();
    inject(&mut stack, 1000, ack, 0x10, &[], 801);
    assert!(matches!(
        stack.poll_tcp_async(802),
        AsyncTcpProgress::Failed
    ));
    assert_eq!(stack.device.outgoing.len(), count);
    assert!(stack.async_tcp.is_none());
}

#[test]
fn active_clean_handshake_and_request_sample_rtt_in_order() {
    let mut stack = syn();
    let initial = stack.async_tcp.unwrap().initial_seq;
    inject(&mut stack, 999, initial + 1, 0x12, &[], 40);
    assert_eq!(stack.async_tcp.unwrap().deadline, 160);
    inject(
        &mut stack,
        1000,
        initial + 1 + REQUEST.len() as u32,
        0x10,
        &[],
        120,
    );
    assert_eq!(stack.async_tcp.unwrap().rtt.rto_ticks(), 145);
}

fn window_frame(
    stack: &NetworkStack,
    port: u16,
    ack: u32,
    window: u16,
    syn: bool,
) -> std::vec::Vec<u8> {
    let mut sender = self::stack();
    sender.address = TARGET;
    sender
        .send_tcp_with_window(
            stack.device.mac(),
            stack.address,
            REMOTE_PORT,
            port,
            REMOTE_SEQ - u32::from(syn),
            ack,
            if syn { 0x12 } else { 0x10 },
            &[],
            window,
        )
        .unwrap();
    super::tests::option::with_options(sender.device.outgoing.pop().unwrap(), &[])
}

fn update(stack: &mut NetworkStack, ack: u32, window: u16, tick: u64) -> AsyncTcpProgress {
    let op = stack.async_tcp.unwrap();
    stack.device.incoming.push_back(window_frame(
        stack,
        op.local_port,
        ack,
        window,
        matches!(op.phase, AsyncTcpPhase::Syn { .. }),
    ));
    stack.poll_tcp_async(tick)
}

fn last_tcp(stack: &NetworkStack) -> net::TcpPacket<'_> {
    parse_tcp(
        parse_ipv4_frame(stack.device.outgoing.last().unwrap())
            .unwrap()
            .payload,
    )
    .unwrap()
}

#[test]
fn active_persist_caps_rejects_unsent_ack_and_reopens_after_probe_ack() {
    let mut stack = syn();
    let first = stack.async_tcp.unwrap().initial_seq + 1;
    update(&mut stack, first, 0, 1);
    assert!(last_tcp(&stack).payload.is_empty());
    let mut due = 101;
    let mut interval = 100;
    for _ in 0..12 {
        let before = stack.device.outgoing.len();
        stack.poll_tcp_async(due - 1);
        assert_eq!(stack.device.outgoing.len(), before);
        stack.poll_tcp_async(due);
        assert_eq!(last_tcp(&stack).payload, b"q");
        let deadline = stack.async_tcp.unwrap().deadline;
        update(&mut stack, first + 2, 100, due + 1);
        assert_eq!(stack.async_tcp.unwrap().deadline, deadline);
        update(&mut stack, first, 0, due + 2);
        interval = (interval * 2).min(6000);
        due += interval;
        assert_eq!(stack.async_tcp.unwrap().probe_due, due);
    }
    update(&mut stack, first + 1, 2, due);
    assert_eq!(last_tcp(&stack).payload, b"ue");
    update(&mut stack, first + 3, u16::MAX, due + 1);
    assert_eq!(last_tcp(&stack).payload, b"ry");
    assert!(matches!(
        inject(&mut stack, REMOTE_SEQ, first + 5, 0x19, b"ok", due + 2),
        AsyncTcpProgress::Complete { len: 2, .. }
    ));
}

#[test]
fn active_contraction_preserves_partial_ack_and_bounds_suffix_retry() {
    let (mut stack, ack) = connected();
    update(&mut stack, ack - 3, 0, 2);
    stack.poll_tcp_async(102);
    assert_eq!(last_tcp(&stack).payload, b"e");
    update(&mut stack, ack - 3, 2, 103);
    let before = stack.device.outgoing.len();
    stack.poll_tcp_async(202);
    assert_eq!(stack.device.outgoing.len(), before);
    stack.poll_tcp_async(203);
    assert_eq!(last_tcp(&stack).payload, b"er");
    assert_eq!(last_tcp(&stack).sequence, ack - 3);
    update(&mut stack, ack, 256, 204);
    assert!(stack.async_tcp.unwrap().request_acked);
    assert_eq!(stack.async_tcp.unwrap().rtt.rto_ticks(), 200);
}

#[test]
fn active_zero_window_silence_device_failure_and_cancel_reclaim_request() {
    for case in 0..3 {
        let mut stack = syn();
        let first = stack.async_tcp.unwrap().initial_seq + 1;
        update(&mut stack, first, 0, 1);
        stack.device.fail_transmit = case == 1;
        let result = stack.poll_tcp_async(101);
        match case {
            0 => assert!(matches!(
                stack.poll_tcp_async(301),
                AsyncTcpProgress::Failed
            )),
            1 => assert!(matches!(result, AsyncTcpProgress::Failed)),
            _ => stack.cancel_socket_async(),
        }
        assert!(stack.async_tcp.is_none());
        assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 302));
        assert_eq!(stack.async_tcp.unwrap().flight.sent, 0);
    }
}

#[test]
fn compatibility_default_mss_and_window_split_large_request_without_unsent_ack() {
    let mut stack = stack();
    let port = stack.next_port;
    let first = (0x1020_3040u32 ^ u32::from(port)) + 1;
    stack.device.incoming.push_back(arp(&stack));
    for (offset, window, syn) in [
        (0, 0, true),
        (0, 900, false),
        (800, 50, false),
        (536, 12, false),
        (548, 900, false),
    ] {
        stack
            .device
            .incoming
            .push_back(window_frame(&stack, port, first + offset, window, syn));
    }
    stack
        .device
        .incoming
        .push_back(frame(&stack, port, REMOTE_SEQ, first + 1000, 0x19, b"done"));
    let mut output = [0; 4];
    let data = [42; 1000];
    assert_eq!(
        stack.tcp_exchange(TARGET, REMOTE_PORT, &data, &mut output),
        Some(4)
    );
    let lengths: std::vec::Vec<_> = stack
        .device
        .outgoing
        .iter()
        .filter_map(|f| parse_tcp(parse_ipv4_frame(f)?.payload))
        .filter(|tcp| !tcp.payload.is_empty())
        .map(|tcp| (tcp.sequence, tcp.payload.len()))
        .collect();
    assert_eq!(
        lengths,
        [(first, 536), (first + 536, 12), (first + 548, 452)]
    );
}

#[test]
fn active_syn_advertises_decoder_bound_and_small_offer_caps_retry() {
    let mut stack = syn();
    assert_eq!(last_tcp(&stack).maximum_segment_size, Some(1400));
    let op = stack.async_tcp.unwrap();
    let first = op.initial_seq + 1;
    let reply = super::tests::option::with_options(
        window_frame(&stack, op.local_port, first, 100, true),
        &[2, 4, 0, 2],
    );
    stack.device.incoming.push_back(reply);
    stack.poll_tcp_async(1);
    assert_eq!(last_tcp(&stack).payload, b"qu");
    stack.poll_tcp_async(101);
    assert_eq!(last_tcp(&stack).payload, b"qu");
    update(&mut stack, first + 2, 256, 102);
    assert_eq!(last_tcp(&stack).payload, b"er");
    update(&mut stack, first + 4, 256, 103);
    assert_eq!(last_tcp(&stack).payload, b"y");
    assert_eq!(last_tcp(&stack).flags, 0x18);
    stack.cancel_socket_async();
    assert!(stack.async_tcp.is_none());
}

#[test]
fn active_close_retries_exact_fin_and_only_exact_ack_releases_tuple() {
    let (mut stack, ack) = connected();
    let port = stack.async_tcp.unwrap().local_port;
    assert!(matches!(
        inject(&mut stack, REMOTE_SEQ, ack, 0x19, b"ok", 2),
        AsyncTcpProgress::Complete { .. }
    ));
    let count = stack.device.outgoing.len();
    for (seq, number, flags) in [(1002, ack + 1, 0x10), (1003, ack + 2, 0x10), (1002, 0, 4)] {
        stack
            .device
            .incoming
            .push_back(frame(&stack, port, seq, number, flags, &[]));
        stack.poll_tcp_passive(101);
    }
    assert_eq!(stack.device.outgoing.len(), count);
    stack.poll_tcp_passive(102);
    let fin = last_tcp(&stack);
    assert_eq!(
        (fin.flags, fin.sequence, fin.acknowledgment),
        (0x11, ack, 1003)
    );
    assert_eq!(stack.last_ack[0].unwrap().deadline, 302);
    stack.next_port = port;
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 103));
    assert_ne!(stack.async_tcp.unwrap().local_port, port);
    stack
        .device
        .incoming
        .push_back(frame(&stack, port, 1003, ack + 1, 0x10, &[]));
    stack.poll_tcp_passive(302);
    assert!(stack.last_ack.iter().all(Option::is_none));
    assert_eq!(stack.device.outgoing.len(), count + 1);
    stack.cancel_socket_async();
}

#[test]
fn compatibility_last_ack_saturation_exhaustion_and_failure_reclaim_records() {
    let mut stack = compatibility_script(b"ok", false);
    assert_eq!(
        stack.tcp_exchange(TARGET, REMOTE_PORT, REQUEST, &mut [0; 4]),
        Some(2)
    );
    assert_eq!(last_tcp(&stack).flags, 0x11);
    let mut peer = stack.last_ack[0].unwrap().peer;
    for _ in 1..LAST_ACK_SLOTS {
        peer.local_port += 1;
        stack.close_active(peer, 0, 100).unwrap();
    }
    let before = stack.device.outgoing.len();
    assert!(!stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 1));
    assert_eq!(stack.device.outgoing.len(), before);
    stack.device.fail_transmit = true;
    stack.poll_tcp_passive(100);
    assert!(stack.last_ack[0].is_none());
    stack.device.fail_transmit = false;
    for tick in [100, 300, 700] {
        for _ in 1..LAST_ACK_SLOTS {
            stack.poll_tcp_passive(tick);
        }
    }
    assert!(stack.last_ack.iter().all(Option::is_none));
    assert_eq!(
        stack.device.outgoing.len(),
        before + 2 * (LAST_ACK_SLOTS - 1)
    );
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 701));
    stack.cancel_socket_async();
    stack.close_active(peer, 702, 100).unwrap();
    assert!(stack.stop_for_power());
    assert!(stack.last_ack.iter().all(Option::is_none));
}

#[test]
fn consecutive_blocking_exchanges_settle_each_final_ack_without_a_passive_poll() {
    let mut stack = stack();
    let mut closing: Option<TcpServerPeer> = None;
    for _ in 0..3 * LAST_ACK_SLOTS {
        // The peer's final ACK for the previous close arrives while the next
        // blocking exchange owns the receive path, before its ARP reply.
        if let Some(peer) = closing {
            let (seq, ack) = (peer.remote_sequence, peer.local_sequence + 1);
            for (seq, ack, flags) in [(seq + 1, ack, 0x10), (seq, ack + 1, 0x10)] {
                let inexact = frame(&stack, peer.local_port, seq, ack, flags, &[]);
                stack.device.incoming.push_back(inexact);
                assert!(stack.receive_ipv4());
                stack.rx.owner = PacketOwner::Free;
                assert_eq!(stack.last_ack.iter().flatten().count(), 1);
            }
            let exact = frame(&stack, peer.local_port, seq, ack, 0x10, &[]);
            stack.device.incoming.push_back(exact);
        }
        let port = stack.next_port;
        let initial = 0x1020_3040u32 ^ u32::from(port);
        let ack = initial.wrapping_add(1 + REQUEST.len() as u32);
        for incoming in [
            arp(&stack),
            frame(
                &stack,
                port,
                REMOTE_SEQ - 1,
                initial.wrapping_add(1),
                0x12,
                &[],
            ),
            frame(&stack, port, REMOTE_SEQ, ack, 0x19, b"ok"),
        ] {
            stack.device.incoming.push_back(incoming);
        }
        assert_eq!(
            stack.tcp_exchange(TARGET, REMOTE_PORT, REQUEST, &mut [0; 4]),
            Some(2)
        );
        // Only the close that just finished may still be waiting.
        assert_eq!(stack.last_ack.iter().flatten().count(), 1);
        closing = stack.last_ack.iter().flatten().next().map(|op| op.peer);
    }
}

#[test]
fn active_sparse_response_first_arrival_and_ordered_fin_across_wrap() {
    let mut stack = syn();
    let first = stack.async_tcp.unwrap().initial_seq + 1;
    let base = u32::MAX - 2;
    inject(&mut stack, base - 1, first, 0x12, &[], 1);
    let ack = first + REQUEST.len() as u32;
    assert_eq!(last_tcp(&stack).window, 128);
    for (offset, payload, flags) in [(5, &b"fg"[..], 0x19), (3, b"deX", 0x18), (2, b"", 0x11)] {
        assert!(matches!(
            inject(
                &mut stack,
                base.wrapping_add(offset),
                ack,
                flags,
                payload,
                2
            ),
            AsyncTcpProgress::Pending
        ));
        assert_eq!(last_tcp(&stack).acknowledgment, base);
    }
    inject(&mut stack, base, ack, 0x18, b"ab", 3);
    assert_eq!(last_tcp(&stack).window, 126);
    let AsyncTcpProgress::Complete { bytes, len } =
        inject(&mut stack, base + 1, ack, 0x18, b"XcYY", 4)
    else {
        panic!()
    };
    assert_eq!(&bytes[..len], b"abcdefg");
    assert_eq!(last_tcp(&stack).acknowledgment, base.wrapping_add(8));
}

#[test]
fn active_sparse_capacity_cancel_and_reuse_clear_all_positions() {
    let (mut stack, ack) = connected();
    inject(&mut stack, REMOTE_SEQ + 1, ack, 0x19, &[7; 127], 2);
    assert_eq!(last_tcp(&stack).acknowledgment, REMOTE_SEQ);
    stack.cancel_socket_async();
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 3));
    let map = stack.async_tcp.unwrap().response;
    assert!(map.fin.is_none());
    assert!((0..128).all(|i| !map.contains(i)));
}

#[test]
fn guest_tcp_profile_probe_checks_wrap_credit_and_ordered_fin() {
    assert!(tcp_profile_probe());
}

#[test]
fn compatibility_two_segment_flight_accepts_cumulative_ack_only_inside_credit() {
    for (credit, accepted) in [(1000, true), (999, false)] {
        let mut stack = stack();
        let port = stack.next_port;
        let first = (0x1020_3040u32 ^ u32::from(port)) + 1;
        stack.device.incoming.push_back(arp(&stack));
        stack
            .device
            .incoming
            .push_back(window_frame(&stack, port, first, credit, true));
        stack
            .device
            .incoming
            .push_back(frame(&stack, port, REMOTE_SEQ, first + 1000, 0x19, b"ok"));
        stack
            .device
            .incoming
            .push_back(frame(&stack, port, REMOTE_SEQ, first, 0x04, &[]));
        let mut output = [0; 2];
        let data = core::array::from_fn::<_, 1000, _>(|i| i as u8);
        assert_eq!(
            stack.tcp_exchange(TARGET, REMOTE_PORT, &data, &mut output),
            accepted.then_some(2)
        );
        let sends: std::vec::Vec<_> = stack
            .device
            .outgoing
            .iter()
            .filter_map(|f| parse_tcp(parse_ipv4_frame(f)?.payload))
            .filter(|tcp| !tcp.payload.is_empty())
            .collect();
        assert_eq!(sends.len(), if accepted { 2 } else { 1 });
        assert_eq!(sends[0].payload, &data[..536]);
        if accepted {
            assert_eq!(sends[1].sequence, first + 536);
            assert_eq!(sends[1].payload, &data[536..]);
            assert_eq!(&output, b"ok");
        } else {
            assert!(stack.last_ack.iter().all(Option::is_none));
            assert_eq!(output, [0; 2]);
        }
    }
}

#[test]
fn advertised_entropy_failure_rejects_transactions_before_transmit_and_recovers() {
    use kernel::entropy::Error;
    let mut stack = stack();
    for error in [
        Error::Busy,
        Error::HealthCheck,
        Error::Exhausted,
        Error::TooLarge,
    ] {
        stack.cpu_word = Err(error);
        assert!(stack.dhcp_attempt().is_none());
        assert!(stack
            .tcp_exchange(TARGET, REMOTE_PORT, REQUEST, &mut [0; 4])
            .is_none());
        assert!(!stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 0));
        assert!(stack.async_tcp.is_none() && stack.device.outgoing.is_empty());
    }
    stack.cpu_word = Ok(u32::MAX);
    assert!(stack.start_tcp_async(TARGET, REMOTE_PORT, REQUEST, 1));
    assert_eq!(stack.async_tcp.unwrap().initial_seq, u32::MAX);
    stack.cancel_socket_async();
    assert!(stack.async_tcp.is_none());
    assert_eq!(protocol_id(Err(Error::Unsupported), 13), Some(13));
}
