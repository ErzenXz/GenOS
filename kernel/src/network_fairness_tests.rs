use super::*;
use kernel::socket::{SocketError, SocketProtocol, SocketSet, SOCKET_BUFFER_CAPACITY};
use std::vec::Vec;

// Fixed scripts, not random fuzz coverage. Keep the seeds and packet/tick inputs.
const SYN_FLOOD_SEED: u64 = 0x5413_0001;
const SLOW_READER_SEED: u64 = 0x5413_0002;
const OWNER_B: SocketOwner = SocketOwner {
    slot: 1,
    incarnation: 7,
};

pub(super) struct Script {
    pub(super) stack: NetworkStack,
    seed: u64,
    frames: Vec<(u64, Vec<u8>)>,
    transmitted: usize,
    pub(super) tick: u64,
}

impl Script {
    pub(super) fn new(seed: u64) -> Self {
        std::eprintln!("TCP fairness script seed={seed:#x}");
        Self {
            stack: stack(),
            seed,
            frames: Vec::new(),
            transmitted: 0,
            tick: 0,
        }
    }

    pub(super) fn record(&mut self, tick: u64) {
        self.tick = tick;
        for frame in &self.stack.device.outgoing[self.transmitted..] {
            self.frames.push((tick, frame.clone()));
        }
        self.transmitted = self.stack.device.outgoing.len();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn packet(
        &mut self,
        peer: TcpServerPeer,
        seq: u32,
        ack: u32,
        flags: u8,
        window: u16,
        payload: &[u8],
        tick: u64,
    ) {
        self.record(tick);
        let frame = wire_frame(&self.stack, peer, seq, ack, flags, window, payload);
        self.frame(frame, tick);
    }

    pub(super) fn frame(&mut self, frame: Vec<u8>, tick: u64) {
        self.record(tick);
        self.frames.push((tick, frame.clone()));
        self.stack.device.incoming.push_back(frame);
        self.stack.pump_passive_rx(tick);
        self.record(tick);
    }

    pub(super) fn poll(&mut self, tick: u64) -> PassiveTcpStreamProgress {
        let result = self.stack.poll_tcp_passive_stream(tick);
        self.record(tick);
        result
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        self.record(self.tick);
        let Some(directory) = std::env::var_os("GENOS_TCP_CAPTURE_DIR") else {
            return;
        };
        // PCAP Ethernet, synthetic one-second timestamps per scheduler tick.
        // Write on failure too, so the exact delivered/transmitted frames survive.
        let mut bytes = Vec::from([
            0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0, 0, 1, 0, 0,
            0,
        ]);
        for (tick, frame) in &self.frames {
            bytes.extend_from_slice(&(*tick as u32).to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            bytes.extend_from_slice(frame);
        }
        let path = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join(std::format!("tcp-fairness-{:08x}.pcap", self.seed)),
            bytes,
        )
        .unwrap();
    }
}

fn syn(peer: TcpServerPeer) -> PassiveTcpSyn {
    PassiveTcpSyn {
        mss: PASSIVE_TCP_MSS,
        target: peer.target,
        remote_port: peer.remote_port,
        local_port: peer.local_port,
        remote_sequence: peer.remote_sequence.wrapping_sub(1),
        source_mac: peer.source_mac,
    }
}

#[test]
fn owner_limits_combine_handshakes_streams_and_distinguish_incarnations() {
    let mut stack = stack();
    let first = peer(41000);
    let mut second = peer(41001);
    second.local_port += 1; // Multiple listeners still share one owner's ceiling.
    assert!(stack.start_tcp_passive(syn(first), OWNER, 0));
    assert!(stack.start_tcp_passive_stream(second, EarlyStreamData::empty(), OWNER, 0));
    let sent = stack.device.outgoing.len();
    assert!(!stack.start_tcp_passive(syn(peer(41002)), OWNER, 0));
    assert!(!stack.start_tcp_passive_stream(peer(41002), EarlyStreamData::empty(), OWNER, 0));
    assert_eq!(
        stack.device.outgoing.len(),
        sent,
        "denial must precede device work"
    );
    assert_eq!(stack.passive_owner_count(OWNER), 2);

    let replacement = SocketOwner {
        incarnation: OWNER.incarnation + 1,
        ..OWNER
    };
    assert!(stack.start_tcp_passive_stream(peer(42000), EarlyStreamData::empty(), replacement, 0));
    assert!(stack.start_tcp_passive_stream(peer(42001), EarlyStreamData::empty(), replacement, 0));
    // Four streams globally, independent of the separate handshake array.
    assert!(stack.start_tcp_passive_stream(peer(43000), EarlyStreamData::empty(), OWNER_B, 0));
    assert!(!stack.start_tcp_passive_stream(peer(43001), EarlyStreamData::empty(), OWNER_B, 0));
    stack.cancel_tcp_passive(PassiveTcpFailure {
        target: first.target,
        remote_port: first.remote_port,
        local_port: first.local_port,
    });
    stack.cancel_tcp_passive_stream(second);
    assert_eq!(stack.passive_owner_count(OWNER), 0);
    assert_eq!(stack.passive_owner_count(replacement), 2);
    stack.device.fail_transmit = true;
    assert!(!stack.start_tcp_passive(syn(first), OWNER, 1));
    assert_eq!(
        stack.passive_owner_count(OWNER),
        0,
        "failed construction rolls back"
    );
    stack.device.fail_transmit = false;
    assert!(stack.start_tcp_passive(syn(first), OWNER, 1));
    assert!(stack.start_tcp_passive_stream(second, EarlyStreamData::empty(), OWNER, 1));
}

#[test]
fn duplicate_syn_flood_cannot_extend_retries_or_block_another_owner() {
    let mut script = Script::new(SYN_FLOOD_SEED);
    let attackers = [peer(41000), peer(41001)];
    for attacker in attackers {
        assert!(script.stack.start_tcp_passive(syn(attacker), OWNER, 0));
    }
    let mut healthy = peer(42000);
    healthy.local_port += 1;
    assert!(script.stack.start_tcp_passive(syn(healthy), OWNER_B, 0));
    script.record(0);
    let handshake = script.stack.passive_tcp[2].unwrap();
    healthy.local_sequence = handshake.local_sequence.wrapping_add(1);
    script.packet(
        healthy,
        healthy.remote_sequence,
        healthy.local_sequence,
        0x10,
        256,
        &[],
        1,
    );
    let PassiveTcpProgress::Established(established, early) = script.stack.poll_tcp_passive(1)
    else {
        panic!("seed={SYN_FLOOD_SEED:#x}: second owner handshake starved");
    };
    assert_eq!(established, healthy);
    assert!(script
        .stack
        .start_tcp_passive_stream(healthy, early, OWNER_B, 1));
    assert!(script
        .stack
        .start_tcp_passive_stream_send(healthy, b"healthy", 1));
    script.record(1);
    let mut corrupt = wire_frame(
        &script.stack,
        healthy,
        healthy.remote_sequence,
        healthy.local_sequence + 7,
        0x10,
        256,
        &[],
    );
    *corrupt.last_mut().unwrap() ^= 0x80;
    script.frame(corrupt, 2);
    assert!(!script.stack.passive_streams[0].unwrap().send_completed);
    script.packet(
        healthy,
        healthy.remote_sequence,
        healthy.local_sequence + 7,
        0x10,
        256,
        &[],
        2,
    );
    assert!(matches!(script.poll(2), PassiveTcpStreamProgress::SendComplete(p) if p == healthy));
    assert!(script.stack.consume_tcp_passive_stream_send(healthy));
    let deadline = script.stack.passive_streams[0].unwrap().deadline;
    script.packet(
        healthy,
        healthy.remote_sequence,
        healthy.local_sequence + 7,
        0x10,
        256,
        &[],
        2,
    );
    assert_eq!(script.stack.passive_streams[0].unwrap().deadline, deadline);

    let mut failures = 0;
    for tick in 2..=PASSIVE_TCP_RETRY_TICKS * RETRIES as u64 {
        for attacker in attackers {
            for _ in 0..8 {
                script.packet(
                    attacker,
                    attacker.remote_sequence - 1,
                    0,
                    0x02,
                    256,
                    &[],
                    tick,
                );
            }
        }
        // Same-tick duplicate SYNs cannot trigger any extra SYN-ACKs.
        for operation in script.stack.passive_tcp.iter().flatten() {
            assert!(
                operation.deadline <= PASSIVE_TCP_RETRY_TICKS * operation.attempts as u64,
                "seed={SYN_FLOOD_SEED:#x}: duplicate SYN extended lifetime"
            );
        }
        for _ in 0..PASSIVE_TCP_HANDSHAKE_SLOTS {
            if matches!(
                script.stack.poll_tcp_passive(tick),
                PassiveTcpProgress::Failed(_)
            ) {
                failures += 1;
            }
        }
        script.record(tick);
    }
    assert_eq!(failures, 2);
    assert_eq!(script.stack.passive_owner_count(OWNER), 0);
    for attacker in attackers {
        let transmissions = script
            .stack
            .device
            .outgoing
            .iter()
            .filter(|frame| {
                let ip = parse_ipv4_frame(frame).unwrap();
                let tcp = parse_tcp(ip.payload).unwrap();
                tcp.destination_port == attacker.remote_port && tcp.flags == 0x12
            })
            .count();
        assert_eq!(transmissions, RETRIES, "seed={SYN_FLOOD_SEED:#x}");
        assert!(script.stack.start_tcp_passive(syn(attacker), OWNER, 76));
    }
    script.record(76);
    assert_eq!(script.stack.passive_owner_count(OWNER_B), 1);
    script.stack.cancel_tcp_passive_stream(healthy);
    assert_eq!(script.stack.passive_owner_count(OWNER_B), 0);
}

#[test]
fn slow_readers_cannot_starve_other_owner_retry_exhaustion_or_cleanup() {
    let mut script = Script::new(SLOW_READER_SEED);
    let mut peers = [peer(41000), peer(41001), peer(42000), peer(42001)];
    for peer in &mut peers[2..] {
        peer.local_port += 1;
    }
    let mut apps = [SocketSet::new(), SocketSet::new()];
    let mut handles = [0; 4];
    for (index, peer) in peers.into_iter().enumerate() {
        let owner = if index < 2 { OWNER } else { OWNER_B };
        let app = &mut apps[index / 2];
        let listener = if index % 2 == 0 {
            let handle = app.open(owner, SocketProtocol::TcpStream).unwrap();
            app.bind(owner, handle, peer.local_port).unwrap();
            app.listen(owner, handle, 2).unwrap();
            handle
        } else {
            app.listener_handle(peer.local_port).unwrap()
        };
        app.queue_incoming(owner, listener, peer).unwrap();
        handles[index] = app.accept(owner, listener).unwrap();
        assert!(script
            .stack
            .start_tcp_passive_stream(peer, EarlyStreamData::empty(), owner, 0));
        app.push_receive(owner, handles[index], &[9; 128]).unwrap();
    }
    script.record(0);
    // Fill both transport receive cells without letting any application drain.
    for phase in 0..2 {
        for peer in peers {
            script.packet(
                peer,
                1000 + phase * 128,
                5000,
                0x18,
                256,
                &[phase as u8 + 1; 128],
                phase as u64 + 1,
            );
        }
    }
    for (index, peer) in peers.into_iter().enumerate() {
        let owner = if index < 2 { OWNER } else { OWNER_B };
        let app = &mut apps[index / 2];
        let slot = script.stack.stream_slot(peer).unwrap();
        let operation = script.stack.passive_streams[slot].unwrap();
        assert_eq!(operation.receive_len, 128);
        assert_eq!(operation.deferred.len(), 128);
        assert_eq!(receive_window(&operation), 0);
        assert_eq!(
            app.push_receive(owner, handles[index], b"overflow"),
            Err(SocketError::WouldBlock)
        );
    }
    assert!(!script.stack.start_tcp_passive_stream(
        peer(43000),
        EarlyStreamData::empty(),
        OWNER,
        2
    ));
    assert_eq!(script.stack.passive_owner_count(OWNER), 2);
    assert_eq!(script.stack.passive_owner_count(OWNER_B), 2);
    apps[1].send(OWNER_B, handles[2], b"lost").unwrap();
    let mut outgoing = [0; SOCKET_BUFFER_CAPACITY];
    let len = apps[1]
        .begin_server_send(OWNER_B, handles[2], 1, &mut outgoing)
        .unwrap();
    assert!(script
        .stack
        .start_tcp_passive_stream_send(peers[2], &outgoing[..len], 2));
    apps[1].send(OWNER_B, handles[2], &[3; 124]).unwrap();
    assert_eq!(
        apps[1].status(OWNER_B, handles[2]).unwrap().queued_send,
        128
    );
    assert_eq!(
        apps[1].send(OWNER_B, handles[2], b"overflow"),
        Err(SocketError::WouldBlock)
    );
    // Four permanently unread receive events must all rotate into service.
    let mut seen = [false; 4];
    for _ in 0..PASSIVE_TCP_STREAM_SLOTS {
        let PassiveTcpStreamProgress::Received { peer, len, .. } = script.poll(3) else {
            panic!("missing receive")
        };
        assert_eq!(len, 128);
        seen[peers.iter().position(|p| *p == peer).unwrap()] = true;
    }
    assert!(seen.into_iter().all(|value| value));
    // Run the same peer-death and idle-expiry events in chronological order.
    // The one-second RTO now outlives the unchanged 200-tick idle lifetime;
    // stalled peers must expire while the lost flight continues retrying.
    let mut retries = 0;
    let mut failed = false;
    let mut reset = false;
    for tick in 4..=702 {
        if tick == 180 {
            script.packet(peers[3], 1256, 0, 0x04, 0, &[], tick);
        }
        if tick == 201 {
            for peer in &peers[..2] {
                script.packet(*peer, 1128, 5000, 0x18, 256, &[2; 128], tick);
            }
        }
        let before = script.stack.device.outgoing.len();
        for _ in 0..PASSIVE_TCP_STREAM_SLOTS {
            match script.poll(tick) {
                PassiveTcpStreamProgress::Failed(p) if p == peers[2] => failed = true,
                PassiveTcpStreamProgress::Reset(p) if p == peers[3] => reset = true,
                _ => {}
            }
        }
        retries += script.stack.device.outgoing[before..]
            .iter()
            .filter(|frame| {
                let ip = parse_ipv4_frame(frame).unwrap();
                let tcp = parse_tcp(ip.payload).unwrap();
                tcp.destination_port == peers[2].remote_port && tcp.payload == b"lost"
            })
            .count();
        if tick == 180 {
            assert!(reset);
            assert_eq!(script.stack.passive_owner_count(OWNER), 2);
            assert_eq!(script.stack.passive_owner_count(OWNER_B), 1);
        }
        if tick == 202 {
            assert_eq!(script.stack.passive_owner_count(OWNER), 0);
            assert_eq!(script.stack.passive_owner_count(OWNER_B), 1);
            assert!(!failed, "a live flight uses its own retry deadline");
        }
        assert!(
            retries < RETRIES,
            "seed={SLOW_READER_SEED:#x}: retry budget exceeded"
        );
    }
    assert!(
        failed,
        "seed={SLOW_READER_SEED:#x}: retry exhaustion postponed"
    );
    assert_eq!(retries, RETRIES - 1);
    apps[1].fail(OWNER_B, handles[2]).unwrap();
    assert!(script.stack.passive_streams.iter().all(Option::is_none));
    for (index, owner) in [OWNER, OWNER_B].into_iter().enumerate() {
        assert_eq!(apps[index].close_owner(owner), 3);
        assert_eq!(apps[index].len_owner(owner), 0);
    }
    for (index, peer) in peers.into_iter().enumerate() {
        let owner = if index < 2 { OWNER } else { OWNER_B };
        assert!(script
            .stack
            .start_tcp_passive_stream(peer, EarlyStreamData::empty(), owner, 703));
    }
    script.record(703);
    assert_eq!(SOCKET_BUFFER_CAPACITY, 128);
}

#[test]
fn handshake_exhaustion_and_establishment_transfer_preserve_owner_budget() {
    let mut stack = stack();
    for index in 0..PASSIVE_TCP_HANDSHAKE_SLOTS {
        assert!(stack.start_tcp_passive(syn(peer(44000 + index as u16)), owner_for_slot(index), 0));
    }
    let fresh = SocketOwner {
        slot: 9,
        incarnation: 1,
    };
    let before = stack.device.outgoing.len();
    assert!(!stack.start_tcp_passive(syn(peer(45000)), fresh, 0));
    assert_eq!(stack.device.outgoing.len(), before);
    assert_eq!(stack.passive_owner_count(fresh), 0);
    for tick in [25, 50, 75] {
        for _ in 0..PASSIVE_TCP_HANDSHAKE_SLOTS {
            let _ = stack.poll_tcp_passive(tick);
        }
    }
    assert!(stack.passive_tcp.iter().all(Option::is_none));
    let existing = peer(45000);
    let mut next = peer(45001);
    assert!(stack.start_tcp_passive_stream(existing, EarlyStreamData::empty(), OWNER, 76));
    assert!(stack.start_tcp_passive(syn(next), OWNER, 76));
    assert!(!stack.start_tcp_passive(syn(peer(45002)), OWNER, 76));
    next.local_sequence = stack.passive_tcp[0].unwrap().local_sequence.wrapping_add(1);
    packet(
        &mut stack,
        next,
        next.remote_sequence,
        next.local_sequence,
        0x10,
        256,
        &[],
        77,
    );
    let PassiveTcpProgress::Established(established, early) = stack.poll_tcp_passive(77) else {
        panic!("handshake did not establish");
    };
    assert_eq!(stack.passive_owner_count(OWNER), 1);
    assert!(stack.start_tcp_passive_stream(established, early, OWNER, 77));
    assert_eq!(stack.passive_owner_count(OWNER), 2);
    assert!(!stack.start_tcp_passive_stream(peer(45002), EarlyStreamData::empty(), OWNER, 77));
    stack.cancel_tcp_passive_stream(existing);
    stack.cancel_tcp_passive_stream(established);
    assert_eq!(stack.passive_owner_count(OWNER), 0);
}

#[test]
fn owner_ingress_work_is_shared_bounded_and_reclaimed_at_next_tick() {
    let mut script = Script::new(0x5413_0003);
    let peers = [peer(41000), peer(41001), peer(42000)];
    for (index, peer) in peers.into_iter().enumerate() {
        assert!(script.stack.start_tcp_passive_stream(
            peer,
            EarlyStreamData::empty(),
            if index < 2 { OWNER } else { OWNER_B },
            0
        ));
    }
    let before = script.stack.device.outgoing.len();
    for index in 0..64 {
        let peer = peers[index % 2];
        script.packet(peer, 999, 5000, 0x18, 256, b"x", 1);
    }
    assert_eq!(script.stack.device.outgoing.len() - before, 8);
    // The sibling owner still gets its own allowance in the very same tick.
    script.packet(peers[2], 1000, 5000, 0x18, 256, b"useful", 1);
    let slot = script.stack.stream_slot(peers[2]).unwrap();
    assert_eq!(script.stack.passive_streams[slot].unwrap().receive_len, 6);
    // Cancellation/reallocation cannot replenish an attacker's tick charge.
    script.stack.cancel_tcp_passive_stream(peers[0]);
    assert!(script
        .stack
        .start_tcp_passive_stream(peers[0], EarlyStreamData::empty(), OWNER, 1));
    script.packet(peers[0], 1000, 5000, 0x18, 256, b"later", 1);
    let slot = script.stack.stream_slot(peers[0]).unwrap();
    assert_eq!(script.stack.passive_streams[slot].unwrap().receive_len, 0);
    script.packet(peers[0], 1000, 5000, 0x18, 256, b"later", 2);
    assert_eq!(script.stack.passive_streams[slot].unwrap().receive_len, 5);
    // Ledger exhaustion denies rather than forgetting earlier charges.
    for slot in 2..8 {
        assert!(script.stack.admit_owner_ingress(
            SocketOwner {
                slot,
                incarnation: 1
            },
            2
        ));
    }
    assert!(script.stack.admit_owner_ingress(OWNER_B, 2));
    assert!(!script.stack.admit_owner_ingress(
        SocketOwner {
            slot: 9,
            incarnation: 1
        },
        2
    ));
    assert!(script.stack.admit_owner_ingress(
        SocketOwner {
            slot: 9,
            incarnation: 1
        },
        3
    ));
    for peer in peers {
        script.stack.cancel_tcp_passive_stream(peer);
    }
    assert_eq!(script.stack.passive_owner_count(OWNER), 0);
    assert_eq!(script.stack.passive_owner_count(OWNER_B), 0);
}

#[test]
fn handshake_and_stream_share_ingress_credit_across_receive_callers() {
    let mut script = Script::new(0x5413_0006);
    let stream = peer(48000);
    let handshake = peer(48001);
    let healthy = peer(48002);
    assert!(script
        .stack
        .start_tcp_passive_stream(stream, EarlyStreamData::empty(), OWNER, 0));
    assert!(script.stack.start_tcp_passive(syn(handshake), OWNER, 0));
    assert!(script
        .stack
        .start_tcp_passive_stream(healthy, EarlyStreamData::empty(), OWNER_B, 0));
    let acknowledgment = script.stack.passive_tcp[0]
        .unwrap()
        .local_sequence
        .wrapping_add(1);
    let before = script.stack.device.outgoing.len();
    // Both arrays must spend the same eight credits, through either caller.
    for index in 0..8 {
        let (peer, sequence, ack, flags, payload): (_, _, _, _, &[u8]) = if index % 2 == 0 {
            (handshake, handshake.remote_sequence - 1, 0, 0x02, &[])
        } else {
            (
                stream,
                stream.remote_sequence - 1,
                stream.local_sequence,
                0x18,
                b"x",
            )
        };
        let frame = wire_frame(&script.stack, peer, sequence, ack, flags, 256, payload);
        if (index / 2) % 2 == 0 {
            script.frame(frame, 1);
        } else {
            script.record(1);
            script.frames.push((1, frame.clone()));
            script.stack.device.incoming.push_back(frame);
            assert!(script.stack.receive_active_rx(1));
            script.record(1);
        }
    }
    assert_eq!(script.stack.device.outgoing.len() - before, 4);
    // Exhaustion denies state changes in either array, not just responses.
    script.packet(
        handshake,
        handshake.remote_sequence,
        acknowledgment,
        0x10,
        256,
        &[],
        1,
    );
    assert!(!script.stack.passive_tcp[0].unwrap().established);
    script.packet(
        stream,
        stream.remote_sequence,
        stream.local_sequence,
        0x18,
        256,
        b"denied",
        1,
    );
    assert_eq!(
        script.stack.passive_streams[script.stack.stream_slot(stream).unwrap()]
            .unwrap()
            .receive_len,
        0
    );
    script.packet(
        healthy,
        healthy.remote_sequence,
        healthy.local_sequence,
        0x18,
        256,
        b"useful",
        1,
    );
    assert_eq!(
        script.stack.passive_streams[script.stack.stream_slot(healthy).unwrap()]
            .unwrap()
            .receive_len,
        6
    );
    // Next tick restores credit, and transferring the handshake preserves ownership.
    script.packet(
        handshake,
        handshake.remote_sequence,
        acknowledgment,
        0x10,
        256,
        &[],
        2,
    );
    let PassiveTcpProgress::Established(established, early) = script.stack.poll_tcp_passive(2)
    else {
        panic!("shared credit did not recover at the next tick");
    };
    assert!(script
        .stack
        .start_tcp_passive_stream(established, early, OWNER, 2));
    for peer in [stream, established, healthy] {
        script.stack.cancel_tcp_passive_stream(peer);
    }
    assert_eq!(script.stack.passive_owner_count(OWNER), 0);
    assert_eq!(script.stack.passive_owner_count(OWNER_B), 0);
    assert!(script.stack.start_tcp_passive(syn(handshake), OWNER, 2));
    let failure = handshake_failure(&script.stack.passive_tcp[0].unwrap());
    script.stack.cancel_tcp_passive(failure);
    assert_eq!(script.stack.passive_owner_count(OWNER), 0);
}

#[test]
fn pending_syn_refills_cannot_starve_another_listener_or_overwrite_queued_work() {
    let mut script = Script::new(0x5413_0004);
    let mut peers = [peer(47000), peer(47001), peer(47002), peer(47003)];
    peers[1].local_port += 1;
    for peer in peers {
        script.packet(peer, peer.remote_sequence - 1, 0, 0x02, 256, &[], 0);
    }
    // Full/duplicate input cannot overwrite an already queued listener's SYN.
    script.packet(peers[0], 999, 0, 0x02, 256, &[], 0);
    script.packet(peer(47004), 999, 0, 0x02, 256, &[], 0);
    assert_eq!(script.stack.pending_syns.iter().flatten().count(), 4);
    let healthy = script.stack.pending_syns[1].unwrap();
    let mut served = false;
    for _ in 0..PASSIVE_TCP_HANDSHAKE_SLOTS {
        let PassiveTcpProgress::Syn(value) = script.stack.poll_tcp_passive(0) else {
            panic!("queued SYN lost");
        };
        if value == healthy {
            served = true;
            assert!(script.stack.start_tcp_passive(value, OWNER_B, 0));
            break;
        }
        script.packet(peers[0], 999, 0, 0x02, 256, &[], 0);
    }
    assert!(served, "refilled first cell starved another listener");
    script.stack.cancel_tcp_passive(PassiveTcpFailure {
        target: healthy.target,
        remote_port: healthy.remote_port,
        local_port: healthy.local_port,
    });
    // Drain all queued work; every cell remains reusable after cancellation.
    for _ in 0..PASSIVE_TCP_HANDSHAKE_SLOTS {
        script.stack.poll_tcp_passive(0);
    }
    assert!(script.stack.pending_syns.iter().all(Option::is_none));
    assert_eq!(script.stack.passive_owner_count(OWNER_B), 0);
    script.packet(peers[1], 999, 0, 0x02, 256, &[], 1);
    assert!(
        matches!(script.stack.poll_tcp_passive(1), PassiveTcpProgress::Syn(value) if value == healthy)
    );
}

#[test]
fn ready_handshake_refills_cannot_starve_other_completions_retries_or_new_syns() {
    let mut script = Script::new(0x5413_0005);
    let attacker = peer(48000);
    let healthy = peer(48001);
    let waiting = peer(48002);
    assert!(script.stack.start_tcp_passive(syn(attacker), OWNER, 0));
    assert!(script.stack.start_tcp_passive(syn(healthy), OWNER_B, 0));
    script.stack.passive_tcp[0].as_mut().unwrap().established = true;
    // Owner B must get scheduled retries and expiry while owner A repeatedly
    // completes in the lowest slot and a third peer waits for admission.
    script.packet(waiting, 999, 0, 0x02, 256, &[], 0);
    let mut expired = false;
    let mut admitted = false;
    let mut tick = 0;
    for attempt in 1..=RETRIES {
        tick = PASSIVE_TCP_RETRY_TICKS * attempt as u64;
        for _ in 0..2 * PASSIVE_TCP_HANDSHAKE_SLOTS {
            match script.stack.poll_tcp_passive(tick) {
                PassiveTcpProgress::Established(value, _) => {
                    assert_eq!(value.remote_port, attacker.remote_port);
                    assert!(script.stack.start_tcp_passive(syn(attacker), OWNER, tick));
                    let op = script.stack.passive_tcp[0].unwrap();
                    script.packet(
                        attacker,
                        attacker.remote_sequence,
                        op.local_sequence.wrapping_add(1),
                        0x10,
                        256,
                        &[],
                        tick,
                    );
                }
                PassiveTcpProgress::Failed(value) => {
                    assert_eq!(value.remote_port, healthy.remote_port);
                    expired = true;
                }
                PassiveTcpProgress::Syn(value) => {
                    assert_eq!(value.remote_port, waiting.remote_port);
                    admitted = true;
                }
                _ => {}
            }
            script.record(tick);
        }
        if attempt < RETRIES {
            let op = script.stack.passive_tcp[1].expect("retry released healthy owner early");
            assert_eq!(
                op.attempts,
                attempt + 1,
                "ready first handshake starved another owner's retry"
            );
        }
    }
    assert!(
        expired,
        "ready first handshake starved another owner's expiry"
    );
    assert!(admitted, "ready handshakes starved pending SYN admission");
    script.stack.cancel_tcp_passive(PassiveTcpFailure {
        target: attacker.target,
        remote_port: attacker.remote_port,
        local_port: attacker.local_port,
    });
    assert_eq!(script.stack.passive_owner_count(OWNER), 0);
    assert_eq!(script.stack.passive_owner_count(OWNER_B), 0);
    assert!(matches!(
        script.stack.poll_tcp_passive(tick),
        PassiveTcpProgress::Idle
    ));
}
