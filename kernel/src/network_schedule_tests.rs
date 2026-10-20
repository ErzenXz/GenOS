//! Bounded seed-addressable compositions through the production TCP machine.
use super::*;

const SEEDS: [u32; 4] = [0xf604_0001, 0xf604_0002, 0xf604_ffff, 0xffff_ffff];
const OWNER: SocketOwner = SocketOwner {
    slot: 0,
    incarnation: 1,
};

struct Schedule {
    stack: NetworkStack,
    peer: TcpServerPeer,
    state: u32,
    tick: u64,
}

impl Schedule {
    fn new(seed: u32) -> Self {
        let mut stack = NetworkStack::new();
        stack.available = true;
        stack.address = [10, 0, 0, 1];
        let peer = TcpServerPeer {
            target: u32::from_be_bytes([10, 0, 0, 2]),
            remote_port: 40000,
            local_port: 18081,
            source_mac: [2, 0, 0, 0, 0, 2],
            remote_sequence: seed,
            local_sequence: seed.wrapping_add(1),
        };
        assert!(stack.start_tcp_passive_stream(peer, EarlyStreamData::empty(), OWNER, 0));
        Self {
            stack,
            peer,
            state: seed,
            tick: 0,
        }
    }

    fn next(&mut self) -> u32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 17;
        self.state ^= self.state << 5;
        self.state
    }

    fn operation(&self) -> PassiveTcpStreamOperation {
        self.stack.passive_streams[self.stack.stream_slot(self.peer).unwrap()].unwrap()
    }

    fn frame(&self, offset: u32, window: u16, payload: &[u8]) -> std::vec::Vec<u8> {
        let mut sender = NetworkStack::new();
        sender.address = self.peer.target.to_be_bytes();
        sender
            .send_tcp_with_window(
                self.stack.device.mac(),
                self.stack.address,
                self.peer.remote_port,
                self.peer.local_port,
                self.peer.remote_sequence.wrapping_add(offset),
                self.operation().local_sequence,
                0x18,
                payload,
                window,
            )
            .unwrap();
        sender.device.outgoing.pop().unwrap()
    }

    fn deliver(&mut self, frame: std::vec::Vec<u8>) {
        self.tick += 1;
        self.stack.device.incoming.push_back(frame);
        self.stack.pump_passive_rx(self.tick);
    }
}

#[test]
fn seeded_corruption_reorder_loss_zero_window_and_failed_recovery() {
    for seed in SEEDS {
        std::eprintln!("F6.4 TCP composition seed={seed:#x}");
        let mut script = Schedule::new(seed);
        let length = 1 + (script.next() % 16) as usize;
        let first = [b'a'; 16];
        let second = [b'b'; 16];
        let head = script.frame(0, 256, &first[..length]);
        let tail = script.frame(length as u32, 256, &second[..length]);
        // A generated truncation and checksum corruption cannot fill a gap.
        let cut = (script.next() as usize) % head.len();
        script.deliver(head[..cut].to_vec());
        let mut corrupt = head.clone();
        *corrupt.last_mut().unwrap() ^= 1 << (script.next() % 8);
        script.deliver(corrupt);
        assert_eq!(script.operation().remote_sequence, seed);
        assert_eq!(script.operation().receive_len, 0);
        script.deliver(tail.clone()); // Reorder the second segment before the first.
        script.deliver(tail); // Duplicate while the first transmission is lost.
        assert_eq!(script.operation().receive_len, 0);
        script.deliver(head); // Recover the lost head, releasing exactly two segments.
        assert_eq!(
            script.operation().remote_sequence,
            seed.wrapping_add(2 * length as u32)
        );
        assert_eq!(&script.operation().receive[..length], &first[..length]);
        assert!(script.stack.consume_tcp_passive_stream_receive(script.peer));
        assert_eq!(&script.operation().receive[..length], &second[..length]);
        assert!(script.stack.consume_tcp_passive_stream_receive(script.peer));
        assert_eq!(script.operation().receive_len, 0);
        assert_eq!(script.operation().stream_received_bytes, 2 * length as u64);

        let zero = script.frame(2 * length as u32, 0, &[]);
        // frame() uses PSH+ACK, which is legal for a zero-byte window update.
        script.deliver(zero);
        assert!(script
            .stack
            .start_tcp_passive_stream_send(script.peer, b"owned", script.tick));
        assert_eq!(script.operation().send_flight, 0);
        assert_eq!(script.operation().send_len, 5);
        assert!(!script.stack.consume_tcp_passive_stream_send(script.peer));
        let probe_tick = script.operation().persist_deadline;
        script.stack.poll_tcp_passive_stream(probe_tick);
        assert_eq!(script.operation().local_sequence, seed.wrapping_add(1));
        assert_eq!(script.operation().send_flight, 0);
        // Recovery of the zero window fails at the next device transmission.
        script.stack.device.fail_transmit = true;
        script.tick = probe_tick;
        let open = script.frame(2 * length as u32, 256, &[]);
        script.deliver(open);
        script.stack.poll_tcp_passive_stream(script.tick);
        assert!(script.operation().failed);
        assert!(matches!(script.stack.poll_tcp_passive_stream(script.tick),
            PassiveTcpStreamProgress::Failed(p) if p == script.peer));
        assert!(script.stack.passive_streams.iter().all(Option::is_none));
        assert!(!script.stack.consume_tcp_passive_stream_send(script.peer));

        // Reuse the released slot, then fail recovery a second time. A failed
        // transmission must never turn the queued application bytes into ACKs.
        assert!(script.stack.start_tcp_passive_stream(
            script.peer,
            EarlyStreamData::empty(),
            OWNER,
            script.tick
        ));
        assert!(!script
            .stack
            .start_tcp_passive_stream_send(script.peer, b"retry", script.tick));
        script.stack.poll_tcp_passive_stream(script.tick);
        assert!(script.stack.passive_streams.iter().all(Option::is_none));
        script.stack.device.fail_transmit = false;
        assert!(script.stack.start_tcp_passive_stream(
            script.peer,
            EarlyStreamData::empty(),
            OWNER,
            script.tick
        ));
        script.stack.cancel_tcp_passive_stream(script.peer);
        assert!(script.stack.passive_streams.iter().all(Option::is_none));
    }
}

#[test]
fn seeded_loss_exhaustion_and_reset_leave_no_stream_owner() {
    for seed in SEEDS {
        let mut script = Schedule::new(seed);
        for round in 0..2 {
            assert!(script
                .stack
                .start_tcp_passive_stream_send(script.peer, b"lost", script.tick));
            let sent = script.stack.device.outgoing.len();
            for retry in 1..RETRIES {
                let deadline = script.operation().deadline;
                script.stack.poll_tcp_passive_stream(deadline - 1);
                assert_eq!(script.stack.device.outgoing.len(), sent + retry - 1);
                script.stack.poll_tcp_passive_stream(deadline);
                assert_eq!(script.operation().attempts, retry + 1);
                assert_eq!(script.operation().send_len, 4);
            }
            script.tick = script.operation().deadline;
            assert!(matches!(script.stack.poll_tcp_passive_stream(script.tick),
                PassiveTcpStreamProgress::Failed(p) if p == script.peer));
            assert_eq!(script.stack.device.outgoing.len(), sent + RETRIES - 1);
            assert_eq!(script.stack.passive_owner_count(OWNER), 0);
            assert!(script.stack.start_tcp_passive_stream(
                script.peer,
                EarlyStreamData::empty(),
                OWNER,
                script.tick
            ));
            std::eprintln!("F6.4 TCP seed={seed:#x} exhausted recovery round={round}");
        }
        let frames = script.stack.device.outgoing.len();
        assert!(script.stack.stop_for_power());
        assert_eq!(script.stack.passive_owner_count(OWNER), 0);
        assert!(!script
            .stack
            .start_tcp_passive_stream_send(script.peer, b"stale", script.tick));
        assert!(script.stack.stop_for_power());
        assert_eq!(script.stack.device.outgoing.len(), frames);
        assert!(script.stack.device.incoming.is_empty());
    }
}

fn cancellation_arp(stack: &NetworkStack, target: [u8; 4]) -> std::vec::Vec<u8> {
    let mut frame = std::vec![0u8; 42];
    frame[..6].copy_from_slice(&stack.device.mac());
    frame[6..12].copy_from_slice(&[2; 6]);
    frame[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
    frame[14..16].copy_from_slice(&1u16.to_be_bytes());
    frame[16..18].copy_from_slice(&0x0800u16.to_be_bytes());
    frame[18..22].copy_from_slice(&[6, 4, 0, 2]);
    frame[22..28].copy_from_slice(&[2; 6]);
    frame[28..32].copy_from_slice(&target);
    frame[32..38].copy_from_slice(&stack.device.mac());
    frame[38..42].copy_from_slice(&stack.address);
    frame
}

#[test]
fn seeded_udp_active_tcp_and_accepted_cancellation_recovery_fails_again() {
    for seed in SEEDS {
        let mut script = Schedule::new(seed);
        let target = script.peer.target.to_be_bytes();
        script.stack.cancel_tcp_passive_stream(script.peer);
        for round in 0..2 {
            script.tick += 1 + u64::from(script.next() % 7);
            // Resolve real ARP and publish a UDP request before cancellation.
            assert!(script
                .stack
                .start_udp_async(target, 9000, b"udp", script.tick));
            assert!(matches!(
                script.stack.poll_udp_async(script.tick),
                AsyncUdpProgress::Pending
            ));
            script
                .stack
                .device
                .incoming
                .push_back(cancellation_arp(&script.stack, target));
            assert!(matches!(
                script.stack.poll_udp_async(script.tick + 1),
                AsyncUdpProgress::Pending
            ));
            let old = script.stack.async_udp.unwrap();
            assert!(matches!(old.phase, AsyncUdpPhase::Response { .. }));
            let mut sender = NetworkStack::new();
            sender.address = target;
            sender
                .send_udp_raw(
                    script.stack.device.mac(),
                    target,
                    script.stack.address,
                    old.remote_port,
                    old.local_port,
                    b"late",
                )
                .unwrap();
            let stale = sender.device.outgoing.pop().unwrap();
            script.stack.cancel_socket_async();
            script.stack.cancel_socket_async();
            assert!(matches!(
                script.stack.poll_udp_async(script.tick + 2),
                AsyncUdpProgress::Idle
            ));
            assert!(script
                .stack
                .start_udp_async(target, 9000, b"new", script.tick + 2));
            script
                .stack
                .device
                .incoming
                .push_back(cancellation_arp(&script.stack, target));
            assert!(matches!(
                script.stack.poll_udp_async(script.tick + 2),
                AsyncUdpProgress::Pending
            ));
            let replacement = script.stack.async_udp.unwrap();
            assert_ne!(replacement.local_port, old.local_port);
            script.stack.device.incoming.push_back(stale);
            assert!(matches!(
                script.stack.poll_udp_async(script.tick + 3),
                AsyncUdpProgress::Pending
            ));
            assert_eq!(
                script.stack.async_udp.unwrap().deadline,
                replacement.deadline
            );
            script.stack.device.fail_transmit = true;
            assert!(matches!(
                script.stack.poll_udp_async(replacement.deadline),
                AsyncUdpProgress::Failed
            ));
            assert!(script.stack.async_udp.is_none());
            script.stack.cancel_socket_async();
            script.stack.device.fail_transmit = false;

            // Active TCP cancellation while SYN is outstanding; a delayed
            // SYN-ACK from its retired wire tuple cannot establish a retry.
            script.tick = replacement.deadline + 1;
            assert!(script
                .stack
                .start_tcp_async(target, 9001, b"tcp", script.tick));
            script
                .stack
                .device
                .incoming
                .push_back(cancellation_arp(&script.stack, target));
            assert!(matches!(
                script.stack.poll_tcp_async(script.tick),
                AsyncTcpProgress::Pending
            ));
            let old = script.stack.async_tcp.unwrap();
            assert!(matches!(old.phase, AsyncTcpPhase::Syn { .. }));
            sender
                .send_tcp_with_window(
                    script.stack.device.mac(),
                    script.stack.address,
                    old.remote_port,
                    old.local_port,
                    seed,
                    old.initial_seq.wrapping_add(1),
                    0x12,
                    &[],
                    256,
                )
                .unwrap();
            let stale = sender.device.outgoing.pop().unwrap();
            script.stack.cancel_socket_async();
            assert!(matches!(
                script.stack.poll_tcp_async(script.tick),
                AsyncTcpProgress::Idle
            ));
            assert!(script
                .stack
                .start_tcp_async(target, 9001, b"retry", script.tick + 1));
            script
                .stack
                .device
                .incoming
                .push_back(cancellation_arp(&script.stack, target));
            assert!(matches!(
                script.stack.poll_tcp_async(script.tick + 1),
                AsyncTcpProgress::Pending
            ));
            let replacement = script.stack.async_tcp.unwrap();
            assert_ne!(replacement.local_port, old.local_port);
            script.stack.device.incoming.push_back(stale);
            assert!(matches!(
                script.stack.poll_tcp_async(script.tick + 2),
                AsyncTcpProgress::Pending
            ));
            assert!(matches!(
                script.stack.async_tcp.unwrap().phase,
                AsyncTcpPhase::Syn { .. }
            ));
            assert_eq!(
                script.stack.async_tcp.unwrap().deadline,
                replacement.deadline
            );
            script.stack.device.fail_transmit = true;
            assert!(matches!(
                script.stack.poll_tcp_async(replacement.deadline),
                AsyncTcpProgress::Failed
            ));
            assert!(script.stack.async_tcp.is_none());
            script.stack.cancel_socket_async();
            script.stack.device.fail_transmit = false;
            script.tick = replacement.deadline + 1;

            // Accepted work uses its exact peer identity for cancellation.
            assert!(script.stack.start_tcp_passive_stream(
                script.peer,
                EarlyStreamData::empty(),
                OWNER,
                script.tick
            ));
            assert!(script.stack.start_tcp_passive_stream_send(
                script.peer,
                b"accepted",
                script.tick
            ));
            let retired = script.peer;
            script.stack.device.fail_transmit = true; // Cancellation RST fails too.
            script.stack.cancel_tcp_passive_stream(retired);
            assert_eq!(script.stack.passive_owner_count(OWNER), 0);
            script.stack.device.fail_transmit = false;
            script.peer.remote_port += 1;
            assert!(script.stack.start_tcp_passive_stream(
                script.peer,
                EarlyStreamData::empty(),
                OWNER,
                script.tick
            ));
            let sent = script.stack.device.outgoing.len();
            script.stack.cancel_tcp_passive_stream(retired);
            assert_eq!(script.stack.device.outgoing.len(), sent);
            assert_eq!(script.stack.passive_owner_count(OWNER), 1);
            script.stack.cancel_tcp_passive_stream(script.peer);
            assert_eq!(script.stack.passive_owner_count(OWNER), 0);
            assert!(script.stack.async_udp.is_none());
            assert!(script.stack.async_tcp.is_none());
            assert!(script.stack.rx.owner == PacketOwner::Free);
            std::eprintln!("F6.4 cancellation seed={seed:#x} round={round} udp=retired tcp=retired accepted=retired retry=failed");
        }
    }
}

#[test]
fn tcp_schedule_generator_has_retained_regression_vector() {
    let mut script = Schedule::new(0xf604_0001);
    assert_eq!(
        [script.next(), script.next(), script.next(), script.next()],
        [0xb687_7b63, 0x648d_c556, 0x58ca_03e5, 0x0e63_587e]
    );
}
