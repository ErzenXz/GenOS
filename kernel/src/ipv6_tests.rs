use super::*;
use std::{vec, vec::Vec};

#[path = "ipv6_neighbor_tests.rs"]
mod neighbor_tests;

const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
const ROUTER_MAC: [u8; 6] = [0x52, 0x55, 0, 0, 0, 2];
const ROUTER: Address = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];

fn router_message() -> Vec<u8> {
    let mut body = vec![0; 56];
    body[0] = 134;
    body[4] = 64;
    body[6..8].copy_from_slice(&1800u16.to_be_bytes());
    body[16..18].copy_from_slice(&[1, 1]);
    body[18..24].copy_from_slice(&ROUTER_MAC);
    body[24..28].copy_from_slice(&[3, 4, 64, 0xc0]);
    body[28..32].copy_from_slice(&3600u32.to_be_bytes());
    body[32..36].copy_from_slice(&1800u32.to_be_bytes());
    body[40..44].copy_from_slice(&[0xfd, 0x42, 0x12, 0x34]);
    body
}

fn wire(source: Address, destination: Address, hop: u8, body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; FRAME_CAPACITY];
    let target = if is_multicast(destination) {
        multicast_mac(destination)
    } else {
        MAC
    };
    let len = write_icmp(
        &mut bytes,
        ROUTER_MAC,
        target,
        source,
        destination,
        hop,
        body,
    )
    .unwrap();
    bytes.truncate(len);
    bytes
}

fn route(bytes: &[u8]) -> Option<(Route, AddressLease)> {
    let mut host = Host::new(MAC, 0);
    host.state = State::RouterSolicitation;
    host.receive(bytes, 0, &mut [0; FRAME_CAPACITY]);
    host.route.zip(host.address)
}

fn configured() -> Host {
    let mut host = Host::new(MAC, 0);
    let mut output = [0; FRAME_CAPACITY];
    host.poll(0, &mut output).unwrap();
    host.poll(100, &mut output).unwrap();
    host.receive(
        &wire(ROUTER, ALL_NODES, 255, &router_message()),
        101,
        &mut output,
    );
    assert_eq!(host.state, State::GlobalDad);
    host.poll(101, &mut output).unwrap();
    host.poll(201, &mut output).unwrap();
    assert_eq!(host.state, State::Ready);
    host
}

fn udp_remote() -> UdpEndpoint {
    UdpEndpoint {
        address: [0x20, 1, 0xd, 0xb8, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 53],
        port: 53,
    }
}

fn udp_reply(host: &Host, remote: UdpEndpoint, bytes: &[u8]) -> Vec<u8> {
    let mut output = vec![0; FRAME_CAPACITY];
    let local = UdpEndpoint {
        address: host.address.unwrap().address,
        port: 49152,
    };
    let len = udp::write_udp(&mut output, ROUTER_MAC, MAC, remote, local, bytes).unwrap();
    output.truncate(len);
    output
}

fn udp_error(original: &[u8], kind: u8, code: u8) -> Vec<u8> {
    let mut body = vec![0; 8];
    body[0] = kind;
    body[1] = code;
    if kind == 2 {
        body[4..8].copy_from_slice(&1280u32.to_be_bytes());
    }
    body.extend_from_slice(&original[14..]);
    wire(ROUTER, parse_frame(original).unwrap().source, 64, &body)
}

#[test]
fn udp_icmp_errors_deliver_only_to_the_exact_transmitted_owner() {
    for (kind, codes) in [(1, 0..=6), (2, 0..=0), (3, 0..=1), (4, 0..=2)] {
        for code in codes {
            for size in [0, 1, UDP_CAPACITY] {
                let mut host = configured();
                let id = host
                    .start_udp(udp_remote(), &[7; UDP_CAPACITY][..size], 202)
                    .unwrap();
                let mut original = [0; FRAME_CAPACITY];
                let len = host.poll(202, &mut original).unwrap();
                let mut error = udp_error(&original[..len], kind, code);
                // Intermediate routers may originate errors; the Ethernet
                // next hop stays pinned. Hop limit may have reached zero.
                error[22..38].copy_from_slice(&udp_remote().address);
                error[69] = 0;
                error[62] = 0x6f;
                error[63..66].fill(0xff); // Mutable traffic class/flow label.
                error[56..58].fill(0);
                let checksum = transport_checksum(
                    udp_remote().address,
                    host.address.unwrap().address,
                    58,
                    &error[54..],
                );
                error[56..58].copy_from_slice(&checksum.to_be_bytes());
                host.receive(&error, 203, &mut [0; FRAME_CAPACITY]);
                assert_eq!(
                    host.start_udp(udp_remote(), b"busy", 203),
                    Err(UdpError::Busy)
                );
                assert_eq!(
                    host.udp_progress(id),
                    Ok(UdpProgress::Failed),
                    "type={kind} code={code} size={size}"
                );
                assert_eq!(host.udp_progress(id), Err(UdpError::StaleRequest));
                let next = host.start_udp(udp_remote(), b"next", 204).unwrap();
                host.poll(204, &mut original).unwrap();
                host.receive(&error, 205, &mut original);
                assert_eq!(host.udp_progress(next), Ok(UdpProgress::Pending));
                host.cancel_udp(next).unwrap();
                assert!(host.udp.is_none());
            }
        }
    }
}

#[test]
fn udp_icmp_errors_reject_all_truncations_and_checksum_valid_foreign_quotes() {
    let mut host = configured();
    let id = host.start_udp(udp_remote(), b"query", 202).unwrap();
    let mut output = [0; FRAME_CAPACITY];
    let len = host.poll(202, &mut output).unwrap();
    let valid = udp_error(&output[..len], 1, 4);
    for length in 0..valid.len() {
        host.receive(&valid[..length], 203, &mut output);
        // Re-encode short quotes so both outer lengths/checksum are valid.
        if length >= HEADER + 4 {
            let body = &valid[HEADER..length];
            host.receive(
                &wire(ROUTER, host.address.unwrap().address, 64, body),
                203,
                &mut output,
            );
        }
        assert_eq!(
            host.udp_progress(id),
            Ok(UdpProgress::Pending),
            "prefix {length}"
        );
    }
    for position in [
        0, 4, 5, 6, 8, 23, 24, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 52,
    ] {
        let mut body = valid[HEADER..].to_vec();
        body[8 + position] ^= 1;
        if position == 0 {
            body[8] ^= 0x10; // Version rather than mutable traffic class.
        }
        host.receive(
            &wire(ROUTER, host.address.unwrap().address, 64, &body),
            203,
            &mut output,
        );
        assert_eq!(
            host.udp_progress(id),
            Ok(UdpProgress::Pending),
            "quote byte {position}"
        );
    }
    for (kind, code, value) in [
        (1, 7, 0),
        (2, 1, 1280),
        (2, 0, 0),
        (3, 2, 0),
        (4, 3, 0),
        (4, 0, 53),
        (5, 0, 0),
    ] {
        let mut body = valid[HEADER..].to_vec();
        body[0] = kind;
        body[1] = code;
        body[4..8].copy_from_slice(&u32::to_be_bytes(value));
        host.receive(
            &wire(ROUTER, host.address.unwrap().address, 64, &body),
            203,
            &mut output,
        );
        assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    }
    for source in [UNSPECIFIED, ALL_NODES] {
        host.receive(
            &wire(source, host.address.unwrap().address, 64, &valid[HEADER..]),
            203,
            &mut output,
        );
    }
    let mut extended = valid[HEADER..].to_vec();
    extended.push(0);
    host.receive(
        &wire(ROUTER, host.address.unwrap().address, 64, &extended),
        203,
        &mut output,
    );
    host.receive(
        &wire(ROUTER, host.link_local, 64, &valid[HEADER..]),
        203,
        &mut output,
    );
    let mut bad = valid.clone();
    bad[6] ^= 2;
    host.receive(&bad, 203, &mut output);
    bad = valid.clone();
    bad[56] ^= 1;
    host.receive(&bad, 203, &mut output);
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    host.receive(&valid, 203, &mut output);
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
}

#[test]
fn udp_icmp_errors_preserve_unsent_terminal_cancel_and_final_deadline_state() {
    let mut host = configured();
    let id = host.start_udp(udp_remote(), b"query", 202).unwrap();
    let mut original = [0; FRAME_CAPACITY];
    let exchange = host.udp.as_ref().unwrap();
    let len = udp::write_udp(
        &mut original,
        MAC,
        ROUTER_MAC,
        exchange.local,
        exchange.remote,
        b"query",
    )
    .unwrap();
    let error = udp_error(&original[..len], 1, 4);
    host.receive(&error, 202, &mut original);
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    host.poll(202, &mut original).unwrap();
    host.receive(
        &udp_reply(&host, udp_remote(), b"answer"),
        203,
        &mut original,
    );
    host.receive(&error, 204, &mut original);
    assert!(matches!(
        host.udp_progress(id),
        Ok(UdpProgress::Complete { len: 6, .. })
    ));
    let next = host.start_udp(udp_remote(), b"query", 205).unwrap();
    let len = host.poll(205, &mut original).unwrap();
    let error = udp_error(&original[..len], 1, 4);
    host.cancel_udp(next).unwrap();
    host.receive(&error, 206, &mut original);
    assert!(host.udp.is_none());
    let last = host.start_udp(udp_remote(), b"query", 207).unwrap();
    let len = host.poll(207, &mut original).unwrap();
    let error = udp_error(&original[..len], 1, 4);
    host.poll(232, &mut original).unwrap();
    host.poll(257, &mut original).unwrap();
    host.receive(&error, 282, &mut original);
    assert_eq!(host.udp_progress(last), Ok(UdpProgress::Failed));
    assert!(host.udp.is_none());
}

#[test]
fn udp_icmp_errors_cover_link_local_and_router_retirement() {
    for retire in [false, true] {
        let mut host = configured();
        let remote = UdpEndpoint {
            address: ROUTER,
            port: 53,
        };
        let id = host.start_udp(remote, b"query", 202).unwrap();
        let mut output = [0; FRAME_CAPACITY];
        let len = host.poll(202, &mut output).unwrap();
        let error = udp_error(&output[..len], 3, 0);
        if retire {
            host.route.as_mut().unwrap().router_until = 203;
        }
        host.receive(&error, 203, &mut output);
        assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
        assert_eq!(host.route.is_none(), retire);
        assert!(host.udp.is_none());
    }
}

#[test]
fn udp_uses_selected_source_exact_endpoints_and_mandatory_checksum() {
    let mut host = configured();
    let id = host.start_udp(udp_remote(), b"query", 202).unwrap();
    let mut output = [0; FRAME_CAPACITY];
    let len = host.poll(202, &mut output).unwrap();
    let packet = parse_frame(&output[..len]).unwrap();
    assert_eq!(packet.source, host.address.unwrap().address);
    assert_eq!(packet.destination, udp_remote().address);
    assert_eq!(packet.next_header, 17);
    assert!(valid_transport(&packet));
    assert_eq!(&packet.payload[..4], &[0xc0, 0, 0, 53]);
    assert_eq!(&packet.payload[8..], b"query");
    let reply = udp_reply(&host, udp_remote(), b"answer");
    assert!(host.receive(&reply, 203, &mut output).is_none());
    let UdpProgress::Complete { bytes, len } = host.udp_progress(id).unwrap() else {
        panic!()
    };
    assert_eq!(&bytes[..len], b"answer");
    assert!(bytes[len..].iter().all(|b| *b == 0));
    assert_eq!(host.udp_progress(id), Err(UdpError::StaleRequest));
    assert!(host.udp.is_none());
}

#[test]
fn udp_rejects_truncation_corruption_foreign_tuples_and_ethernet_destinations() {
    let mut host = configured();
    let id = host.start_udp(udp_remote(), b"query", 202).unwrap();
    let mut output = [0; FRAME_CAPACITY];
    let valid = udp_reply(&host, udp_remote(), b"answer");
    // A reply cannot complete an exchange before its first transmission.
    host.receive(&valid, 202, &mut output);
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    host.poll(202, &mut output).unwrap();
    for len in 0..valid.len() {
        host.receive(&valid[..len], 203, &mut output);
        assert_eq!(
            host.udp_progress(id),
            Ok(UdpProgress::Pending),
            "prefix {len}"
        );
    }
    for position in [0, 6, 14, 18, 21, 22, 38, 54, 56, 58, 60, 62] {
        let mut bad = valid.clone();
        if position == 14 {
            bad[position] ^= 0x10; // Version, not the traffic class.
        } else if position == 21 {
            bad[position] = 0; // Other positive hop limits are valid.
        } else {
            bad[position] ^= 1;
        }
        host.receive(&bad, 203, &mut output);
        assert_eq!(
            host.udp_progress(id),
            Ok(UdpProgress::Pending),
            "byte {position}"
        );
    }
    let mut remote = udp_remote();
    remote.port += 1;
    host.receive(&udp_reply(&host, remote, b"answer"), 203, &mut output);
    remote = udp_remote();
    remote.address[15] += 1;
    host.receive(&udp_reply(&host, remote, b"answer"), 203, &mut output);
    let mut zero_checksum = valid.clone();
    zero_checksum[60..62].fill(0);
    host.receive(&zero_checksum, 203, &mut output);
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    host.receive(&valid, 203, &mut output);
    assert!(matches!(
        host.udp_progress(id),
        Ok(UdpProgress::Complete { len: 6, .. })
    ));
}

#[test]
fn udp_budgets_timeout_cancel_and_delayed_reply_preserve_slot_ownership() {
    let mut host = configured();
    let id = host
        .start_udp(udp_remote(), &[7; UDP_CAPACITY], 202)
        .unwrap();
    assert_eq!(
        host.start_udp(udp_remote(), b"busy", 202),
        Err(UdpError::Busy)
    );
    let mut output = [0; FRAME_CAPACITY];
    for tick in [202, 227, 252] {
        assert!(host.poll(tick, &mut output).is_some());
        assert!(host.poll(tick + 1, &mut output).is_none());
        assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    }
    assert!(host.poll(277, &mut output).is_none());
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    let next = host.start_udp(udp_remote(), b"new", 278).unwrap();
    assert_eq!(host.cancel_udp(id), Err(UdpError::StaleRequest));
    host.poll(278, &mut output).unwrap();
    // Port 49152 belongs only to the retired request, even with an exact peer.
    host.receive(&udp_reply(&host, udp_remote(), b"old"), 279, &mut output);
    assert_eq!(host.udp_progress(next), Ok(UdpProgress::Pending));
    host.cancel_udp(next).unwrap();
    assert_eq!(host.udp_progress(next), Err(UdpError::StaleRequest));
    assert!(host.udp.is_none());
    assert_eq!(
        host.start_udp(udp_remote(), &[0; UDP_CAPACITY + 1], 280),
        Err(UdpError::Capacity)
    );
    let mut invalid = udp_remote();
    invalid.port = 0;
    assert_eq!(
        host.start_udp(invalid, b"", 280),
        Err(UdpError::InvalidEndpoint)
    );
    // Exhaustion never wraps onto a tuple belonging to an older exchange.
    host.next_udp_request = 16_384;
    let last = host.start_udp(udp_remote(), b"", 280).unwrap();
    let len = host.poll(280, &mut output).unwrap();
    assert_eq!(
        &parse_frame(&output[..len]).unwrap().payload[..2],
        &[0xff, 0xff]
    );
    host.cancel_udp(last).unwrap();
    assert_eq!(
        host.start_udp(udp_remote(), b"", 281),
        Err(UdpError::Capacity)
    );
}

#[test]
fn udp_overflow_route_loss_and_short_output_never_publish_partial_data() {
    let mut host = configured();
    let id = host.start_udp(udp_remote(), b"", 202).unwrap();
    let mut output = [0xaa; FRAME_CAPACITY];
    for len in 0..FRAME_CAPACITY {
        assert!(host.poll(202, &mut output[..len]).is_none());
        assert!(output.iter().all(|b| *b == 0xaa));
    }
    host.poll(202, &mut output).unwrap();
    host.receive(
        &udp_reply(&host, udp_remote(), &[1; UDP_CAPACITY + 1]),
        203,
        &mut output,
    );
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    let id = host.start_udp(udp_remote(), b"query", 204).unwrap();
    let expiry = host.route.unwrap().router_until;
    host.poll(expiry, &mut output);
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    assert_eq!(
        host.start_udp(udp_remote(), b"query", expiry),
        Err(UdpError::NoRoute)
    );
}

#[test]
fn udp_final_deadline_precedes_receive_and_deprecation_preserves_admitted_work() {
    for receive_tick in [276, 277, 278] {
        let mut host = configured();
        let id = host.start_udp(udp_remote(), b"query", 202).unwrap();
        let mut output = [0; FRAME_CAPACITY];
        for tick in [202, 227, 252] {
            host.poll(tick, &mut output).unwrap();
        }
        host.address.as_mut().unwrap().preferred_until = 253;
        host.receive(
            &udp_reply(&host, udp_remote(), b"reply"),
            receive_tick,
            &mut output,
        );
        if receive_tick == 276 {
            assert!(matches!(
                host.udp_progress(id),
                Ok(UdpProgress::Complete { len: 5, .. })
            ));
        } else {
            assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
        }
    }
}

#[test]
fn source_selection_respects_scope_dad_deprecation_and_supported_next_hops() {
    let mut host = Host::new(MAC, 0);
    assert_eq!(host.select_source(udp_remote().address, 0), None);
    host = configured();
    let address = host.address.unwrap();
    assert_eq!(host.select_source(ROUTER, 202), Some(host.link_local));
    assert_eq!(
        host.select_source(udp_remote().address, 202),
        Some(address.address)
    );
    for address in [
        UNSPECIFIED,
        ALL_NODES,
        [0; 16],
        {
            let mut a = [0; 16];
            a[15] = 1;
            a
        },
        {
            let mut a = [0; 16];
            a[10..12].fill(0xff);
            a[12..].copy_from_slice(&[10, 0, 2, 2]);
            a
        },
    ] {
        assert_eq!(host.select_source(address, 202), None);
    }
    assert_eq!(
        host.select_source(udp_remote().address, address.preferred_until),
        None
    );
    assert_eq!(host.select_source(ROUTER, address.preferred_until), None); // router already expired
    let mut other_link = ROUTER;
    other_link[15] += 1;
    for address in [other_link, address.address] {
        assert_eq!(
            host.start_udp(UdpEndpoint { address, port: 53 }, b"x", 202),
            Err(UdpError::NoRoute)
        );
    }
    let id = host
        .start_udp(
            UdpEndpoint {
                address: ROUTER,
                port: 53,
            },
            b"x",
            202,
        )
        .unwrap();
    let mut output = [0; FRAME_CAPACITY];
    let len = host.poll(202, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().source, host.link_local);
    host.cancel_udp(id).unwrap();
    host.address.as_mut().unwrap().preferred_until = 203;
    assert_eq!(host.select_source(udp_remote().address, 203), None);
    assert_eq!(host.select_source(ROUTER, 203), Some(host.link_local));
    host.state = State::Duplicate;
    assert_eq!(host.select_source(ROUTER, 204), None);
}

#[test]
fn slaac_uses_advertised_prefix_and_probes_both_addresses_before_use() {
    let mut host = Host::new(MAC, 50);
    let mut output = [0; FRAME_CAPACITY];
    let len = host.poll(50, &mut output).unwrap();
    let packet = parse_frame(&output[..len]).unwrap();
    assert_eq!(packet.source, UNSPECIFIED);
    assert_eq!(packet.destination, solicited_node(host.link_local));
    assert_eq!(
        packet.payload.len(),
        24,
        "DAD must not include source link-layer option"
    );
    assert!(valid_transport(&packet));
    assert!(host.poll(149, &mut output).is_none());
    let len = host.poll(150, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 133);
    host.receive(
        &wire(ROUTER, ALL_NODES, 255, &router_message()),
        151,
        &mut output,
    );
    assert_eq!(host.state, State::GlobalDad);
    assert_eq!(
        host.address.unwrap().address[..8],
        [0xfd, 0x42, 0x12, 0x34, 0, 0, 0, 0]
    );
    let len = host.poll(151, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 135);
    assert!(host.poll(250, &mut output).is_none());
    let len = host.poll(251, &mut output).unwrap();
    let echo = parse_frame(&output[..len]).unwrap();
    assert_eq!(echo.payload[0], 128);
    assert_eq!(echo.source, host.address.unwrap().address);
    assert!(valid_transport(&echo));
}

#[test]
fn every_truncation_and_checksum_corruption_fails_closed() {
    let frame = wire(ROUTER, ALL_NODES, 255, &router_message());
    assert!(route(&frame).is_some());
    for len in 0..frame.len() {
        assert!(route(&frame[..len]).is_none(), "len={len}");
    }
    for pos in 54..frame.len() {
        let mut corrupt = frame.clone();
        corrupt[pos] ^= 1;
        assert!(route(&corrupt).is_none(), "byte={pos}");
    }
}

#[test]
fn advertisement_requires_link_local_router_exact_hop_limit_and_valid_lifetimes() {
    assert!(route(&wire(ROUTER, ALL_NODES, 254, &router_message())).is_none());
    let mut global = ROUTER;
    global[0] = 0x20;
    assert!(route(&wire(global, ALL_NODES, 255, &router_message())).is_none());
    let mut body = router_message();
    body[6..8].fill(0);
    assert!(route(&wire(ROUTER, ALL_NODES, 255, &body)).is_none());
    let mut body = router_message();
    body[32..36].copy_from_slice(&7200u32.to_be_bytes());
    assert!(route(&wire(ROUTER, ALL_NODES, 255, &body)).is_none());
    let mut body = router_message();
    body[25] = 0;
    assert!(route(&wire(ROUTER, ALL_NODES, 255, &body)).is_none());
    let mut body = router_message();
    body[18] ^= 2;
    assert!(route(&wire(ROUTER, ALL_NODES, 255, &body)).is_none());
}

#[test]
fn malformed_extensions_fragments_routing_and_jumbograms_are_rejected() {
    let frame = wire(ROUTER, ALL_NODES, 255, &router_message());
    for next in [43, 44, 50, 51, 59, 253] {
        let mut bad = frame.clone();
        bad[20] = next;
        assert!(parse_frame(&bad).is_none());
    }
    let mut bad = frame.clone();
    bad[18..20].fill(0);
    assert!(parse_frame(&bad).is_none());
    let mut extended = frame[..54].to_vec();
    extended[20] = 0;
    extended[18..20].copy_from_slice(&((frame.len() - 54 + 8) as u16).to_be_bytes());
    extended.extend_from_slice(&[58, 0, 1, 4, 0, 0, 0, 0]);
    extended.extend_from_slice(&frame[54..]);
    assert!(route(&extended).is_some());
    extended[57] = 255;
    assert!(parse_frame(&extended).is_none());
}

#[test]
fn duplicate_address_never_becomes_usable() {
    let mut host = Host::new(MAC, 0);
    let mut output = [0; FRAME_CAPACITY];
    host.poll(0, &mut output);
    let mut na = [0; 24];
    na[0] = 136;
    na[8..].copy_from_slice(&host.link_local);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &na), 1, &mut output);
    assert_eq!(host.state, State::Duplicate);
    assert!(host.poll(10000, &mut output).is_none());
    assert!(host.route.is_none());
}

#[test]
fn malformed_neighbor_packets_cannot_create_a_false_duplicate() {
    let mut host = Host::new(MAC, 0);
    let mut output = [0; FRAME_CAPACITY];
    let mut na = [0; 24];
    na[0] = 136;
    na[4] = 0x40;
    na[8..].copy_from_slice(&host.link_local);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &na), 1, &mut output);
    assert_eq!(
        host.state,
        State::LinkLocalDad,
        "solicited multicast NA is invalid"
    );
    na[4] = 0;
    host.receive(&wire(ROUTER, ALL_NODES, 254, &na), 2, &mut output);
    assert_eq!(host.state, State::LinkLocalDad);
}

#[test]
fn neighbor_solicitation_gets_exact_checked_advertisement() {
    let mut host = configured();
    let target = host.address.unwrap().address;
    let mut ns = [0; 32];
    ns[0] = 135;
    ns[8..24].copy_from_slice(&target);
    ns[24] = 1;
    ns[25] = 1;
    ns[26..].copy_from_slice(&ROUTER_MAC);
    let mut output = [0; FRAME_CAPACITY];
    let len = host
        .receive(
            &wire(ROUTER, solicited_node(target), 255, &ns),
            202,
            &mut output,
        )
        .unwrap();
    let reply = parse_frame(&output[..len]).unwrap();
    assert!(valid_transport(&reply));
    assert_eq!(reply.source, target);
    assert_eq!(reply.destination, ROUTER);
    assert_eq!(reply.payload[4], 0x60);
    assert_eq!(&reply.payload[26..], &MAC);
}

#[test]
fn echo_reply_must_match_source_destination_identity_and_payload() {
    let mut host = configured();
    let target = host.address.unwrap().address;
    let mut output = [0; FRAME_CAPACITY];
    let mut body = [
        129, 0, 0, 0, 0x47, 0x36, 0, 1, b'G', b'e', b'n', b'O', b'S', b'6',
    ];
    body[7] = 2;
    host.receive(&wire(ROUTER, target, 64, &body), 202, &mut output);
    assert!(!host.echo_reply);
    body[7] = 1;
    host.receive(&wire(ROUTER, target, 64, &body), 203, &mut output);
    assert!(host.echo_reply);
}

#[test]
fn router_discovery_and_route_expiry_have_bounded_lifetimes() {
    let mut output = [0; FRAME_CAPACITY];
    let mut host = Host::new(MAC, 0);
    for tick in [0, 100, 500, 900, 1300] {
        host.poll(tick, &mut output);
    }
    assert_eq!(host.state, State::Unavailable);
    assert!(host.route.is_none());
    let mut host = configured();
    let expires = host.route.unwrap().router_until;
    let len = host.poll(expires, &mut output).unwrap();
    assert_eq!(host.state, State::RouterSolicitation);
    assert!(host.route.is_none());
    assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 133);
}

#[test]
fn udp_checksum_is_mandatory_on_ipv6() {
    let mut frame = wire(ROUTER, ALL_NODES, 64, &[0; 8]);
    frame[20] = 17;
    frame[54..].copy_from_slice(&[0, 1, 0, 2, 0, 8, 0, 0]);
    assert!(!valid_transport(&parse_frame(&frame).unwrap()));
    let checksum = transport_checksum(ROUTER, ALL_NODES, 17, &frame[54..]);
    frame[60..62].copy_from_slice(&checksum.to_be_bytes());
    assert!(valid_transport(&parse_frame(&frame).unwrap()));
}

#[test]
fn tiny_output_buffers_never_panic_or_write_past_the_slice() {
    for len in 0..62 {
        let mut output = vec![0x5a; len];
        assert!(write_icmp(
            &mut output,
            MAC,
            ROUTER_MAC,
            link_local(MAC),
            ROUTER,
            64,
            &[128; 8]
        )
        .is_none());
        assert!(output.iter().all(|&b| b == 0x5a));
    }
    let mut host = Host::new(MAC, 0);
    assert!(host.poll(0, &mut [0; 16]).is_none());
    assert!(host.poll(1000, &mut [0; 16]).is_none());
    assert_eq!(host.state, State::LinkLocalDad);
    let mut frame = [0; FRAME_CAPACITY];
    host.poll(1000, &mut frame).unwrap();
    assert!(host.poll(1099, &mut frame).is_none());
}

#[test]
fn mac_derived_identifiers_are_stable_across_boots_and_prefixes_without_privacy() {
    let first = Host::new(MAC, 0);
    let reboot = Host::new(MAC, 10_000);
    assert_eq!(first.link_local, reboot.link_local);
    assert_eq!(
        &first.link_local[8..],
        &[0x50, 0x54, 0, 0xff, 0xfe, 0x12, 0x34, 0x56]
    );
    let mut other_mac = MAC;
    other_mac[5] ^= 1;
    assert_ne!(first.link_local, Host::new(other_mac, 0).link_local);
    let mut host = configured();
    let previous = host.address.unwrap().address;
    host.address.as_mut().unwrap().valid_until = 202;
    let mut ra = router_message();
    ra[41] ^= 1;
    host.receive(
        &wire(ROUTER, ALL_NODES, 255, &ra),
        202,
        &mut [0; FRAME_CAPACITY],
    );
    let next = host.address.unwrap().address;
    assert_ne!(next[..8], previous[..8]);
    assert_eq!(next[8..], previous[8..]);
    assert_eq!(next[8..], first.link_local[8..]);
    assert_eq!(host.state, State::GlobalDad);
}

#[test]
fn rdnss_validates_whole_lists_renews_expires_and_withdraws() {
    let mut host = configured();
    let mut out = [0; FRAME_CAPACITY];
    let server = udp_remote().address;
    let ra = |servers: &[Address], lifetime: u32| {
        let mut body = router_message();
        body.extend_from_slice(&[25, 1 + 2 * servers.len() as u8, 0, 0]);
        body.extend_from_slice(&lifetime.to_be_bytes());
        for address in servers {
            body.extend_from_slice(address);
        }
        body
    };
    let mut duplicate = ra(&[ROUTER], 60);
    duplicate.extend_from_slice(&ra(&[server], 1)[56..]);
    for bad in [
        ra(&[], 2),
        ra(&[server, UNSPECIFIED], 1),
        ra(&[ALL_NODES], 2),
        duplicate,
    ] {
        let old = host.route;
        host.receive(&wire(ROUTER, ALL_NODES, 255, &bad), 202, &mut out);
        assert_eq!(host.resolver(202), None);
        assert_eq!(host.route, old);
    }
    for (tick, body, expected) in [
        (203, ra(&[server, ROUTER], 1), Some(server)),
        (302, router_message(), Some(server)),
        (303, router_message(), None),
        (304, ra(&[server], u32::MAX), Some(server)),
        (305, ra(&[ROUTER], 0), Some(server)),
        (306, ra(&[ROUTER, server], 0), None),
        (307, ra(&[ROUTER], 60), Some(ROUTER)),
    ] {
        host.receive(&wire(ROUTER, ALL_NODES, 255, &body), tick, &mut out);
        assert_eq!(host.resolver(tick), expected);
    }
}

fn peer_advertisement(source: Address, destination: Address, flags: u8) -> Vec<u8> {
    let mut na = [0; 32];
    na[0] = 136;
    na[4] = flags;
    na[8..24].copy_from_slice(&source);
    na[24..26].copy_from_slice(&[2, 1]);
    na[26..].copy_from_slice(&ROUTER_MAC);
    wire(source, destination, 255, &na)
}

#[test]
fn socket_on_link_lookup_pins_peer_and_exhausts_cache_until_expiry() {
    let mut host = configured();
    let mut out = [0; FRAME_CAPACITY];
    let local = host.address.unwrap().address;
    let mut remote = UdpEndpoint {
        address: local,
        port: 53,
    };
    host.reachable_ticks = 50;
    for i in 1..=4 {
        let now = 202 + 3 * u64::from(i - 1u8);
        remote.address[15] = i;
        let id = host.start_socket_udp(remote, b"question", now).unwrap();
        assert!(host.poll(now, &mut out[..100]).is_none());
        let len = host.poll(now, &mut out).unwrap();
        let ns = parse_frame(&out[..len]).unwrap();
        assert!(valid_transport(&ns));
        assert_eq!(ns.destination, solicited_node(remote.address));
        assert_eq!(ns.source, local);
        assert_eq!(&ns.payload[8..24], &remote.address);
        for bad in [
            peer_advertisement(remote.address, local, 0x20),
            peer_advertisement(remote.address, host.link_local, 0x60),
            peer_advertisement(ROUTER, local, 0xe0),
        ] {
            host.receive(&bad, now + 1, &mut out);
            assert!(host.poll(now + 1, &mut out).is_none());
        }
        host.receive(
            &peer_advertisement(remote.address, local, 0x60),
            now + 1,
            &mut out,
        );
        let len = host.poll(now + 1, &mut out).unwrap();
        let udp = parse_frame(&out[..len]).unwrap();
        assert_eq!(udp.destination, remote.address);
        assert_eq!(&udp.payload[8..], b"question");
        let reply = udp::write_udp(
            &mut out,
            ROUTER_MAC,
            MAC,
            remote,
            UdpEndpoint {
                address: local,
                port: 49151 + (i as u16 - 1) * 2 + 1,
            },
            b"yes",
        )
        .unwrap();
        host.receive(&out[..reply], now + 2, &mut []);
        assert!(matches!(
            host.udp_progress(id),
            Ok(UdpProgress::Complete { len: 3, .. })
        ));
        let cached = host.start_socket_udp(remote, b"cached", now + 2).unwrap();
        let len = host.poll(now + 2, &mut out).unwrap();
        assert_eq!(parse_frame(&out[..len]).unwrap().next_header, 17);
        host.cancel_udp(cached).unwrap();
    }
    remote.address[15] = 5;
    assert_eq!(
        host.start_socket_udp(remote, b"full", 252),
        Err(UdpError::Capacity)
    );
    let id = host.start_socket_udp(remote, b"new", 253).unwrap();
    host.cancel_udp(id).unwrap();
    assert_eq!(host.peers.iter().flatten().count(), 3);
}

#[test]
fn link_local_resolution_without_router_exhausts_and_rejects_late_na() {
    let mut host = configured();
    host.lose_router();
    let mut out = [0; FRAME_CAPACITY];
    host.poll(202, &mut out).unwrap();
    let mut remote = UdpEndpoint {
        address: ROUTER,
        port: 53,
    };
    remote.address[15] = 99;
    let id = host.start_socket_udp(remote, b"request", 203).unwrap();
    for tick in [203, 303, 403] {
        let len = host.poll(tick, &mut out).unwrap();
        assert_eq!(parse_frame(&out[..len]).unwrap().payload[0], 135);
    }
    host.receive(
        &peer_advertisement(remote.address, host.link_local, 0x60),
        503,
        &mut out,
    );
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    assert!(host.peers.iter().all(Option::is_none));
    let next = host.start_socket_udp(remote, b"again", 504).unwrap();
    host.poll(504, &mut out).unwrap();
    host.cancel_udp(next).unwrap();
    host.receive(
        &peer_advertisement(remote.address, host.link_local, 0x60),
        505,
        &mut out,
    );
    assert!(host.peers.iter().all(Option::is_none));
}

#[test]
fn independent_prefix_withdrawal_fails_direct_udp_and_renumbering_requires_dad() {
    let mut host = configured();
    let original = host.address.unwrap();
    let mut out = [0; FRAME_CAPACITY];
    let mut ra = router_message();
    ra[41] ^= 1;
    let peer: Address = ra[40..56].try_into().unwrap();
    ra[27] = 0x80;
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 202, &mut out);
    assert!(host.on_link(peer, 202));
    assert!(host.replacement.is_none());
    let id = host
        .start_socket_udp(
            UdpEndpoint {
                address: peer,
                port: 53,
            },
            b"query",
            203,
        )
        .unwrap();
    ra[28..36].fill(0);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 204, &mut out);
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    assert!(!host.on_link(peer, 204));
    assert_eq!(host.address, Some(original));
    ra[27] = 0x40;
    ra[28..36].copy_from_slice(&router_message()[28..36]);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 205, &mut out);
    assert!(!host.on_link(peer, 205));
    host.address.as_mut().unwrap().valid_until = 206;
    let len = host.poll(206, &mut out).unwrap();
    let dad = parse_frame(&out[..len]).unwrap();
    assert_eq!(dad.source, UNSPECIFIED);
    assert_eq!(&dad.payload[8..16], &peer[..8]);
    assert_eq!(host.select_source(udp_remote().address, 206), None);
    host.poll(306, &mut out).unwrap();
    assert_eq!(
        &host.select_source(udp_remote().address, 306).unwrap()[..8],
        &peer[..8]
    );
}

#[test]
fn on_link_prefix_capacity_does_not_evict_a_live_route() {
    let mut host = configured();
    let mut ra = router_message();
    ra[27] = 0x80;
    ra[28..32].copy_from_slice(&1u32.to_be_bytes());
    ra[32..36].fill(0);
    let mut out = [0; FRAME_CAPACITY];
    for i in 1..=4 {
        ra[41] = i;
        host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 202, &mut out);
        assert_eq!(host.on_link(ra[40..56].try_into().unwrap(), 202), i < 4);
    }
    let mut peer: Address = ra[40..56].try_into().unwrap();
    peer[1] = 1;
    assert!(host.on_link(peer, 301));
    assert!(!host.on_link(peer, 302));
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 302, &mut out);
    peer[1] = 4;
    assert!(host.on_link(peer, 302));
}

#[test]
fn udp_closed_port_limits_errors_quotes_and_refills_only_after_success() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    let remote = udp_remote();
    let mut input = udp_reply(&host, remote, &[7; 1400]);
    let mut corrupt = input.clone();
    corrupt[80] ^= 1;
    assert!(host.receive(&corrupt, 202, &mut output).is_none());
    for source in [UNSPECIFIED, ALL_NODES, host.link_local] {
        let invalid = udp_reply(
            &host,
            UdpEndpoint {
                address: source,
                port: 53,
            },
            b"x",
        );
        assert!(host.receive(&invalid, 202, &mut output).is_none());
    }
    assert!(host.receive(&input, 202, &mut output[..1293]).is_none());
    let len = host.receive(&input, 202, &mut output).unwrap();
    assert_eq!(len, 1294);
    let error = parse_frame(&output[..len]).unwrap();
    assert!(valid_transport(&error));
    assert_eq!(error.destination, remote.address);
    assert_eq!(&error.payload[..2], &[1, 4]);
    assert_eq!(&error.payload[8..], &input[14..1246]);
    assert!(host.receive(&input, 301, &mut output).is_none());
    input = udp_reply(&host, remote, b"x");
    let original = input.len();
    input.extend_from_slice(&[42; 16]);
    assert_eq!(host.receive(&input, 302, &mut output), Some(original + 48));
    let id = host.start_udp(remote, b"open", 303).unwrap();
    let mut foreign = remote;
    foreign.port += 1;
    assert!(host
        .receive(&udp_reply(&host, foreign, b"other"), 403, &mut output)
        .is_none());
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    host.cancel_udp(id).unwrap();
}

#[test]
fn path_mtu_exact_quote_only_decreases_one_path_then_expires() {
    let mut host = configured();
    host.route.as_mut().unwrap().mtu = 1500;
    let remote = udp_remote();
    let local = host.address.unwrap().address;
    let mut output = [0; FRAME_CAPACITY];
    for (i, reported, expected) in [
        (0, 1279u32, 1500),
        (1, 1420, 1420),
        (2, 1480, 1420),
        (3, 1280, 1280),
    ] {
        let tick = 202 + i * 2;
        let id = host.start_udp(remote, b"probe", tick).unwrap();
        let len = host.poll(tick, &mut output).unwrap();
        let mut body = udp_error(&output[..len], 2, 0)[54..].to_vec();
        body[4..8].copy_from_slice(&reported.to_be_bytes());
        let before = host.path_mtu(local, remote.address, ROUTER_MAC, tick);
        body[48] ^= 1;
        host.receive(&wire(ROUTER, local, 64, &body), tick + 1, &mut output);
        assert_eq!(
            host.path_mtu(local, remote.address, ROUTER_MAC, tick + 1),
            before
        );
        body[48] ^= 1;
        host.receive(&wire(ROUTER, local, 64, &body), tick + 1, &mut output);
        assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
        assert_eq!(
            host.path_mtu(local, remote.address, ROUTER_MAC, tick + 1),
            expected
        );
        assert_eq!(host.path_mtu(local, ROUTER, ROUTER_MAC, tick + 1), 1500);
        assert_eq!(host.path_mtu(local, remote.address, MAC, tick + 1), 1500);
    }
    assert_eq!(
        host.path_mtu(local, remote.address, ROUTER_MAC, 60208),
        1280
    );
    assert_eq!(
        host.path_mtu(local, remote.address, ROUTER_MAC, 60209),
        1500
    );
}

#[test]
fn peer_override_after_cache_expiry_cancels_pinned_retry() {
    let mut host = configured();
    let mut out = [0; FRAME_CAPACITY];
    let mut peer = ROUTER;
    peer[15] = 9;
    host.reachable_ticks = 1;
    let id = host
        .start_socket_udp(
            UdpEndpoint {
                address: peer,
                port: 53,
            },
            b"query",
            202,
        )
        .unwrap();
    host.poll(202, &mut out).unwrap();
    host.receive(
        &peer_advertisement(peer, host.link_local, 0x60),
        203,
        &mut out,
    );
    host.poll(203, &mut out).unwrap();
    let mut na = peer_advertisement(peer, host.link_local, 0x60);
    na[11] ^= 1;
    na[85] ^= 1;
    na[56..58].fill(0);
    let sum = transport_checksum(peer, host.link_local, 58, &na[54..]);
    na[56..58].copy_from_slice(&sum.to_be_bytes());
    host.receive(&na, 204, &mut out);
    assert!(host.poll(228, &mut out).is_none());
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
}

#[test]
fn entropy_identifiers_renew_rotate_require_dad_and_handle_exhaustion() {
    assert!(!Host::with_entropy(MAC, 0, || None).randomized());
    assert!(!Host::with_entropy(MAC, 0, || Some([0; 8])).randomized());
    let mut host = Host::with_entropy(MAC, 0, || Some([7; 8]));
    assert!(host.randomized());
    assert_ne!(host.link_local, link_local(MAC));
    assert_eq!(host.link_local[8], 4);
    let mut out = [0; FRAME_CAPACITY];
    host.poll(0, &mut out).unwrap();
    host.poll(100, &mut out).unwrap();
    let mut ra = router_message();
    ra[6..8].fill(0xff);
    ra[28..36].fill(0xff);
    let message = wire(ROUTER, ALL_NODES, 255, &ra);
    host.random = Some(|| None);
    host.receive(&message, 101, &mut out);
    assert!(host.address.is_none());
    host.random = Some(|| Some([8; 8]));
    host.receive(&message, 102, &mut out);
    host.poll(102, &mut out).unwrap();
    host.poll(202, &mut out).unwrap();
    let old = host.address.unwrap().address;
    assert_eq!(old[8..], [8; 8]);
    host.random = Some(|| None);
    host.receive(&message, 203, &mut out);
    assert_eq!(host.address.unwrap().address, old);
    host.neighbor = Some(neighbor::Neighbor::new());
    let tick = host.rotate_at;
    host.poll(tick, &mut out);
    assert_eq!(host.address.unwrap().address, old);
    assert!(host.rotate_at > tick);
    let tick = host.rotate_at;
    host.random = Some(|| Some([12; 8]));
    let id = host.start_udp(udp_remote(), b"query", tick).unwrap();
    host.poll(tick, &mut out).unwrap();
    assert_eq!(host.address.unwrap().address, old);
    host.cancel_udp(id).unwrap();
    let n = host.poll(tick + 1, &mut out).unwrap();
    let ns = parse_frame(&out[..n]).unwrap();
    assert_eq!(ns.source, UNSPECIFIED);
    assert_eq!(ns.payload[16..24], [12; 8]);
    assert_eq!(host.select_source(udp_remote().address, tick + 1), None);
    host.receive(&message, tick + 2, &mut out);
    assert!(host.poll(tick + 100, &mut out).is_none());
    host.poll(tick + 101, &mut out).unwrap();
    assert_eq!(
        host.select_source(udp_remote().address, tick + 101)
            .unwrap()[8..],
        [12; 8]
    );
    assert!(!host.owns_address(old, tick + 101));
    host.random = Some(|| Some([16; 8]));
    let tick = host.rotate_at;
    host.poll(tick, &mut out).unwrap();
    let tentative = host.address.unwrap().address;
    host.receive(
        &peer_advertisement(tentative, host.link_local, 0x60),
        tick + 1,
        &mut out,
    );
    assert_eq!(host.state, State::Duplicate);
    assert!(host.address.is_none() && host.route.is_none());
}

#[test]
fn reachable_jitter_bounds_include_failure_and_single_tick() {
    for base in [1, 2, 3, 3000, 360000] {
        assert_eq!(reachable_interval(base, Some(|| None)), base);
        assert_eq!(
            reachable_interval(base, Some(|| Some([0; 8]))),
            base - base / 2
        );
        assert_eq!(
            reachable_interval(base, Some(|| Some([255; 8]))),
            base + base / 2
        );
    }
    let mut host = configured();
    host.random = Some(|| Some([0; 8]));
    let mut out = [0; FRAME_CAPACITY];
    host.receive(
        &peer_advertisement(ROUTER, host.link_local, 0xe0),
        202,
        &mut out,
    );
    host.poll(1701, &mut out);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Reachable));
    host.poll(1702, &mut out);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Stale));
}
