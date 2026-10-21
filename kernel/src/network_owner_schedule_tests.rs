//! Reproducible mixed-owner campaigns. Seeds identify generated packet/order choices;
//! all scheduler time is synthetic and the transport/device are the host harness.
use super::fairness::Script;
use super::*;
use kernel::socket::{SocketError, SocketProtocol, SocketSet, SOCKET_BUFFER_CAPACITY};

const CAMPAIGN_SEED_BASE: u64 = 0x5414_0000;
const CAMPAIGN_SEEDS: u64 = 64;
const CAMPAIGN_ROUNDS: u32 = 100;
const OWNERS: [SocketOwner; 2] = [
    OWNER,
    SocketOwner {
        slot: 1,
        incarnation: 7,
    },
];

fn next(state: &mut u32) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state
}

fn operation(script: &Script, peer: TcpServerPeer) -> PassiveTcpStreamOperation {
    script.stack.passive_streams[script.stack.stream_slot(peer).unwrap()].unwrap()
}

#[test]
fn generated_two_owner_mixed_pressure_campaign_retains_exact_delivery_and_cleanup() {
    for seed_index in 0..CAMPAIGN_SEEDS {
        let seed = CAMPAIGN_SEED_BASE + seed_index;
        let mut random = seed as u32;
        let mut script = Script::new(seed);
        let mut tick = 0;
        for round in 0..CAMPAIGN_ROUNDS {
            let mut peers = [peer(45000), peer(45001), peer(45002), peer(45003)];
            let mut apps = [SocketSet::new(), SocketSet::new()];
            let mut handles = [0; 4];
            for (index, peer) in peers.iter_mut().enumerate() {
                let owner = OWNERS[index / 2];
                let sockets = &mut apps[index / 2];
                peer.local_port += (index / 2) as u16;
                peer.remote_sequence = (seed as u32).wrapping_add(round.wrapping_mul(1024));
                peer.local_sequence = !peer.remote_sequence;
                let listener = if index % 2 == 0 {
                    let handle = sockets.open(owner, SocketProtocol::TcpStream).unwrap();
                    sockets.bind(owner, handle, peer.local_port).unwrap();
                    sockets.listen(owner, handle, 2).unwrap();
                    handle
                } else {
                    sockets.listener_handle(peer.local_port).unwrap()
                };
                sockets.queue_incoming(owner, listener, *peer).unwrap();
                handles[index] = sockets.accept(owner, listener).unwrap();
                assert!(script.stack.start_tcp_passive_stream(
                    *peer,
                    EarlyStreamData::empty(),
                    owner,
                    tick
                ));
                sockets
                    .push_receive(owner, handles[index], &[0xee; 128])
                    .unwrap();
            }
            for owner in OWNERS {
                assert_eq!(script.stack.passive_owner_count(owner), 2);
                assert!(!script.stack.start_tcp_passive_stream(
                    peer(46000),
                    EarlyStreamData::empty(),
                    owner,
                    tick
                ));
            }
            // Vary which owner and sibling sees service first each round.
            let rotation = next(&mut random) as usize % peers.len();
            for offset in 0..peers.len() {
                let index = (rotation + offset) % peers.len();
                let peer = peers[index];
                let owner = OWNERS[index / 2];
                let sockets = &mut apps[index / 2];
                let length = 1 + next(&mut random) as usize % 32;
                let head = [next(&mut random) as u8; 32];
                let tail = [next(&mut random) as u8; 32];
                let first = wire_frame(
                    &script.stack,
                    peer,
                    peer.remote_sequence,
                    peer.local_sequence,
                    0x18,
                    256,
                    &head[..length],
                );
                let second = wire_frame(
                    &script.stack,
                    peer,
                    peer.remote_sequence.wrapping_add(length as u32),
                    peer.local_sequence,
                    0x18,
                    256,
                    &tail[..length],
                );
                tick += 1 + u64::from(next(&mut random) % 3);
                let mut corrupt = first.clone();
                *corrupt.last_mut().unwrap() ^= 1 << (next(&mut random) % 8);
                script.frame(corrupt, tick);
                let truncated = next(&mut random) as usize % first.len();
                script.frame(first[..truncated].to_vec(), tick);
                assert_eq!(operation(&script, peer).receive_len, 0);
                script.frame(second.clone(), tick);
                script.frame(second, tick); // Reordered duplicate while head is lost.
                assert_eq!(operation(&script, peer).receive_len, 0);
                tick += 1 + u64::from(next(&mut random) % 3);
                script.frame(first.clone(), tick); // Delayed recovery.
                assert_eq!(
                    operation(&script, peer).stream_received_bytes,
                    2 * length as u64
                );
                assert_eq!(
                    sockets.push_receive(owner, handles[index], b"blocked"),
                    Err(SocketError::WouldBlock)
                );
                // Transport bytes stay owned while the application's queue is full.
                assert_eq!(&operation(&script, peer).receive[..length], &head[..length]);
                let mut scratch = [0; SOCKET_BUFFER_CAPACITY];
                assert_eq!(
                    sockets.receive(owner, handles[index], &mut scratch),
                    Ok(128)
                );
                assert_eq!(scratch, [0xee; 128]);
                for expected in [&head[..length], &tail[..length]] {
                    let value = operation(&script, peer);
                    assert_eq!(&value.receive[..value.receive_len], expected);
                    sockets
                        .push_receive(owner, handles[index], &value.receive[..value.receive_len])
                        .unwrap();
                    assert!(script.stack.consume_tcp_passive_stream_receive(peer));
                    assert_eq!(
                        sockets.receive(owner, handles[index], &mut scratch),
                        Ok(length)
                    );
                    assert_eq!(&scratch[..length], expected);
                }
                script.frame(first, tick); // Old data cannot enter a drained queue again.
                assert_eq!(operation(&script, peer).receive_len, 0);
                assert_eq!(
                    operation(&script, peer).stream_received_bytes,
                    2 * length as u64
                );
                assert_eq!(
                    sockets.receive(owner, handles[index], &mut scratch),
                    Err(SocketError::WouldBlock)
                );
            }
            // Pick independently which owner loses a send and which peer dies.
            let victim = next(&mut random) as usize % peers.len();
            let dead = (victim + 1 + next(&mut random) as usize % 3) % peers.len();
            let dead_op = operation(&script, peers[dead]);
            script.packet(peers[dead], dead_op.remote_sequence, 0, 0x04, 0, &[], tick);
            for _ in 0..PASSIVE_TCP_STREAM_SLOTS {
                script.poll(tick);
            }
            assert!(script.stack.stream_slot(peers[dead]).is_none());
            let transmission_start = script.stack.device.outgoing.len();
            assert!(script
                .stack
                .start_tcp_passive_stream_send(peers[victim], b"lost", tick));
            let mut deadlines = 0;
            while script.stack.stream_slot(peers[victim]).is_some() {
                tick = operation(&script, peers[victim]).deadline;
                for _ in 0..PASSIVE_TCP_STREAM_SLOTS {
                    script.poll(tick);
                }
                deadlines += 1;
                assert!(
                    deadlines <= RETRIES,
                    "seed={seed:#x} round={round}: retry lifetime"
                );
            }
            assert_eq!(deadlines, RETRIES);
            let transmissions = script.stack.device.outgoing[transmission_start..]
                .iter()
                .filter(|frame| {
                    let ip = parse_ipv4_frame(frame).unwrap();
                    let tcp = parse_tcp(ip.payload).unwrap();
                    tcp.destination_port == peers[victim].remote_port && tcp.payload == b"lost"
                })
                .count();
            assert_eq!(transmissions, RETRIES);
            // All other peers were silent through the retry interval: idle cleanup.
            for _ in 0..PASSIVE_TCP_STREAM_SLOTS {
                script.poll(tick);
            }
            for (index, owner) in OWNERS.into_iter().enumerate() {
                let sockets = &mut apps[index];
                assert_eq!(script.stack.passive_owner_count(owner), 0);
                assert_eq!(sockets.close_owner(owner), 3);
                assert_eq!(sockets.len_owner(owner), 0);
            }
            assert!(script.stack.passive_streams.iter().all(Option::is_none));
            assert!(!script.stack.consume_tcp_passive_stream_send(peers[victim]));
            tick += 1;
            // Next round reuses all four global slots and both owners' budgets.
        }
        std::eprintln!(
            "TCP mixed-owner campaign seed={seed:#x} rounds={CAMPAIGN_ROUNDS} tick={tick}"
        );
    }
}
