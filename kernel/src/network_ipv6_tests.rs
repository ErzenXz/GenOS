//! Exercise the actual shared device pump with IPv4 disabled and enabled.
use super::*;
use std::{vec, vec::Vec};

const ROUTER: ipv6::Address = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];
const ROUTER_MAC: [u8; 6] = [2, 0, 0, 0, 0, 2];

fn advertisement() -> Vec<u8> {
    let mut body = [0; 56];
    body[0] = 134;
    body[6..8].copy_from_slice(&1800u16.to_be_bytes());
    body[16..18].copy_from_slice(&[1, 1]);
    body[18..24].copy_from_slice(&ROUTER_MAC);
    body[24..28].copy_from_slice(&[3, 4, 64, 0xc0]);
    body[28..32].copy_from_slice(&3600u32.to_be_bytes());
    body[32..36].copy_from_slice(&1800u32.to_be_bytes());
    body[40..42].copy_from_slice(&[0xfd, 0x42]);
    icmp(ROUTER, ipv6::ALL_NODES, 255, &body)
}

fn icmp(source: ipv6::Address, target: ipv6::Address, hop: u8, body: &[u8]) -> Vec<u8> {
    let mut frame = vec![0; MAX_FRAME];
    let destination = if ipv6::is_multicast(target) {
        ipv6::multicast_mac(target)
    } else {
        NetworkDevice::new().mac()
    };
    let len = ipv6::write_icmp(
        &mut frame,
        ROUTER_MAC,
        destination,
        source,
        target,
        hop,
        body,
    )
    .unwrap();
    frame.truncate(len);
    frame
}

fn configured(ipv4: bool) -> NetworkStack {
    let mut stack = NetworkStack::new();
    stack.available = ipv4;
    if ipv4 {
        stack.address = [10, 0, 0, 1];
    }
    stack.start_ipv6();
    stack.advance_control(0);
    stack.advance_control(100);
    let mut invalid = advertisement();
    invalid[21] = 64;
    stack.device.incoming.push_back(invalid);
    stack.advance_control(101);
    if ipv4 {
        stack.pump_passive_rx(101);
    }
    assert_eq!(
        stack.ipv6.as_ref().unwrap().state,
        ipv6::State::RouterSolicitation
    );
    stack.device.incoming.push_back(advertisement());
    stack.advance_control(102);
    if ipv4 {
        stack.pump_passive_rx(102);
    }
    assert_eq!(stack.ipv6.as_ref().unwrap().state, ipv6::State::GlobalDad);
    stack.advance_control(103);
    stack.advance_control(203);
    assert_eq!(stack.ipv6.as_ref().unwrap().state, ipv6::State::Ready);
    stack
}

fn udp_response(stack: &NetworkStack, data: &[u8]) -> Vec<u8> {
    // Build a wire response from the emitted request, not from private UDP
    // operation fields; checksum covers the reversed pseudo-header and ports.
    let request = ipv6::parse_frame(stack.device.outgoing.last().unwrap()).unwrap();
    assert_eq!(request.next_header, 17);
    let mut frame = vec![0; 62 + data.len()];
    frame[..6].copy_from_slice(&stack.device.mac());
    frame[6..12].copy_from_slice(&ROUTER_MAC);
    frame[12..14].copy_from_slice(&[0x86, 0xdd]);
    frame[14] = 0x60;
    frame[18..20].copy_from_slice(&((8 + data.len()) as u16).to_be_bytes());
    frame[20] = 17;
    frame[21] = 64;
    frame[22..38].copy_from_slice(&request.destination);
    frame[38..54].copy_from_slice(&request.source);
    frame[54..56].copy_from_slice(&request.payload[2..4]);
    frame[56..58].copy_from_slice(&request.payload[..2]);
    frame[58..60].copy_from_slice(&((8 + data.len()) as u16).to_be_bytes());
    frame[62..].copy_from_slice(data);
    let checksum = ipv6::transport_checksum(request.destination, request.source, 17, &frame[54..]);
    frame[60..62].copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
    frame
}

#[test]
fn ipv6_only_initialization_continues_after_bounded_dhcp_failure() {
    let mut stack = NetworkStack::new();
    // Execute the production initialization path. This memory device has no
    // DHCP server, so every bounded IPv4 configuration attempt exhausts.
    stack.initialize();
    assert!(stack.init_started);
    assert!(!stack.available);
    assert_eq!(stack.address, [0; 4]);
    assert_eq!(
        stack.ipv6.as_ref().unwrap().state,
        ipv6::State::LinkLocalDad
    );
    assert_eq!(stack.device.outgoing.len(), RETRIES);
    stack.advance_control(0);
    stack.advance_control(100);
    stack.device.incoming.push_back(advertisement());
    stack.advance_control(101);
    stack.advance_control(102);
    stack.advance_control(202);
    assert_eq!(stack.ipv6.as_ref().unwrap().state, ipv6::State::Ready);
    assert!(!stack.available);
}

#[test]
fn ipv6_only_and_dual_stack_deliver_udp_through_the_real_frame_pump() {
    for ipv4 in [false, true] {
        let mut stack = configured(ipv4);
        let remote = ipv6::UdpEndpoint {
            address: ROUTER,
            port: 5353,
        };
        let id = stack
            .ipv6
            .as_mut()
            .unwrap()
            .start_udp(remote, b"request", 204)
            .unwrap();
        stack.advance_control(204);
        let reply = udp_response(&stack, b"response");
        stack.device.incoming.push_back(reply);
        stack.advance_control(205);
        if ipv4 {
            stack.pump_passive_rx(205);
        }
        let ipv6::UdpProgress::Complete { bytes, len } =
            stack.ipv6.as_mut().unwrap().udp_progress(id).unwrap()
        else {
            panic!("missing IPv6 response; ipv4={ipv4}")
        };
        assert_eq!(&bytes[..len], b"response");
        assert!(stack.rx.owner == PacketOwner::Free);
        assert_eq!(stack.available, ipv4);
        assert_eq!(stack.address, if ipv4 { [10, 0, 0, 1] } else { [0; 4] });
        let host = stack.ipv6.as_ref().unwrap();
        let address = host.address.unwrap().address;
        // IPv6 control packets remain routable after application completion.
        stack
            .device
            .incoming
            .push_back(icmp(ROUTER, address, 64, &[128, 0, 0, 0, 1, 2, 3, 4]));
        stack.advance_control(206);
        if ipv4 {
            stack.pump_passive_rx(206);
        }
        let reply = ipv6::parse_frame(stack.device.outgoing.last().unwrap()).unwrap();
        assert_eq!(reply.payload[0], 129);
        assert!(ipv6::valid_transport(&reply));
    }
}

#[test]
fn ipv4_only_discovery_timeout_preserves_ipv4_and_device_failure_retires_udp() {
    let mut stack = NetworkStack::new();
    stack.available = true;
    stack.address = [10, 0, 0, 1];
    stack.start_ipv6();
    for tick in [0, 100, 500, 900, 1300] {
        stack.advance_control(tick);
    }
    assert_eq!(stack.ipv6.as_ref().unwrap().state, ipv6::State::Unavailable);
    assert!(stack.available);
    assert!(stack.start_udp_async([10, 0, 0, 2], 53, b"IPv4", 1301));
    assert!(matches!(
        stack.poll_udp_async(1301),
        AsyncUdpProgress::Pending
    ));
    let arp = stack.device.outgoing.last().unwrap();
    assert_eq!(&arp[12..14], &[0x08, 0x06]);
    assert_eq!(&arp[20..22], &[0, 1]);
    assert_eq!(&arp[28..32], &stack.address);
    assert_eq!(&arp[38..42], &[10, 0, 0, 2]);
    let mut arp = vec![0; 42];
    arp[..6].copy_from_slice(&stack.device.mac());
    arp[6..12].copy_from_slice(&ROUTER_MAC);
    arp[12..22].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, 2]);
    arp[22..28].copy_from_slice(&ROUTER_MAC);
    arp[28..32].copy_from_slice(&[10, 0, 0, 2]);
    arp[32..38].copy_from_slice(&stack.device.mac());
    arp[38..42].copy_from_slice(&stack.address);
    stack.device.incoming.push_back(arp);
    assert!(matches!(
        stack.poll_udp_async(1302),
        AsyncUdpProgress::Pending
    ));
    let request = parse_ipv4_frame(stack.device.outgoing.last().unwrap()).unwrap();
    let request = parse_udp(request.payload).unwrap();
    assert_eq!(request.payload, b"IPv4");
    let local_port = request.source_port;
    let mut sender = NetworkStack::new();
    sender
        .send_udp_raw(
            stack.device.mac(),
            [10, 0, 0, 2],
            stack.address,
            53,
            local_port,
            b"IPv4 response",
        )
        .unwrap();
    stack
        .device
        .incoming
        .push_back(sender.device.outgoing.pop().unwrap());
    let AsyncUdpProgress::Complete { bytes, len } = stack.poll_udp_async(1303) else {
        panic!()
    };
    assert_eq!(&bytes[..len], b"IPv4 response");
    assert!(stack.async_udp.is_none());
    stack = configured(false);
    let id = stack
        .ipv6
        .as_mut()
        .unwrap()
        .start_udp(
            ipv6::UdpEndpoint {
                address: ROUTER,
                port: 53,
            },
            b"x",
            204,
        )
        .unwrap();
    stack.device.fail_transmit = true;
    stack.advance_control(204);
    stack.advance_control(205);
    assert_eq!(stack.ipv6.as_ref().unwrap().state, ipv6::State::Unavailable);
    assert_eq!(
        stack.ipv6.as_mut().unwrap().udp_progress(id),
        Ok(ipv6::UdpProgress::Failed)
    );
    assert!(stack.rx.owner == PacketOwner::Free);
}

#[test]
fn live_ra_withdrawal_and_recovery_preserve_ipv4_and_exact_udp_ownership() {
    for ipv4 in [false, true] {
        let mut stack = configured(ipv4);
        let remote = ipv6::UdpEndpoint {
            address: ROUTER,
            port: 53,
        };
        let id = stack
            .ipv6
            .as_mut()
            .unwrap()
            .start_udp(remote, b"old", 204)
            .unwrap();
        stack.advance_control(204);
        let old_reply = udp_response(&stack, b"late");
        let lease = stack.ipv6.as_ref().unwrap().address;
        let mut ra = [0; 16];
        ra[0] = 134;
        stack
            .device
            .incoming
            .push_back(icmp(ROUTER, ipv6::ALL_NODES, 255, &ra));
        stack.advance_control(205);
        if ipv4 {
            stack.pump_passive_rx(205);
        }
        let host = stack.ipv6.as_mut().unwrap();
        assert!(host.route.is_none());
        assert_eq!(host.address, lease);
        assert_eq!(host.udp_progress(id), Ok(ipv6::UdpProgress::Failed));
        assert_eq!(
            host.start_udp(remote, b"denied", 206),
            Err(ipv6::UdpError::NoRoute)
        );
        stack.device.incoming.push_back(advertisement());
        stack.advance_control(206);
        if ipv4 {
            stack.pump_passive_rx(206);
        }
        assert_eq!(stack.ipv6.as_ref().unwrap().state, ipv6::State::Ready);
        stack.advance_control(207); // recovered router echo, no repeated DAD
        let packet = ipv6::parse_frame(stack.device.outgoing.last().unwrap()).unwrap();
        assert_eq!(packet.payload[0], 128);
        let next = stack
            .ipv6
            .as_mut()
            .unwrap()
            .start_udp(remote, b"new", 208)
            .unwrap();
        stack.advance_control(208);
        let reply = udp_response(&stack, b"current");
        stack.device.incoming.push_back(old_reply);
        stack.advance_control(209);
        if ipv4 {
            stack.pump_passive_rx(209);
        }
        assert_eq!(
            stack.ipv6.as_mut().unwrap().udp_progress(next),
            Ok(ipv6::UdpProgress::Pending)
        );
        stack.device.incoming.push_back(reply);
        stack.advance_control(210);
        if ipv4 {
            stack.pump_passive_rx(210);
        }
        let ipv6::UdpProgress::Complete { bytes, len } =
            stack.ipv6.as_mut().unwrap().udp_progress(next).unwrap()
        else {
            panic!("recovered exchange missing; ipv4={ipv4}");
        };
        assert_eq!(&bytes[..len], b"current");
        assert!(stack.rx.owner == PacketOwner::Free);
        assert_eq!(stack.available, ipv4);
        assert_eq!(stack.address, if ipv4 { [10, 0, 0, 1] } else { [0; 4] });
    }
}

#[test]
fn udp6_socket_pump_serializes_cancels_and_recovers_after_timeout() {
    for ipv4 in [true, false] {
        let mut stack = configured(ipv4);
        assert!(!stack.start_udp6_async(ROUTER, 53, &[0; 129]));
        assert!(stack.start_udp6_async(ROUTER, 53, b"old"));
        assert!(!stack.start_udp6_async(ROUTER, 53, b"busy"));
        stack.advance_control(204);
        let late = udp_response(&stack, b"late");
        stack.cancel_socket_async();
        assert!(matches!(stack.poll_udp6_async(), AsyncUdpProgress::Idle));
        assert!(stack.start_udp6_async(ROUTER, 53, b"timeout"));
        stack.device.incoming.push_back(late);
        for tick in [205, 230, 255, 280] {
            stack.advance_control(tick);
            if ipv4 {
                stack.pump_passive_rx(tick);
            }
        }
        assert!(matches!(stack.poll_udp6_async(), AsyncUdpProgress::Failed));
        assert!(stack.start_udp6_async(ROUTER, 53, b"new"));
        stack.advance_control(281);
        stack.device.incoming.push_back(udp_response(&stack, b"ok"));
        stack.advance_control(282);
        if ipv4 {
            stack.pump_passive_rx(282);
        }
        let AsyncUdpProgress::Complete { bytes, len } = stack.poll_udp6_async() else {
            panic!()
        };
        assert_eq!(&bytes[..len], b"ok");
        assert!(matches!(stack.poll_udp6_async(), AsyncUdpProgress::Idle));
    }
}

#[test]
fn leased_dns6_peer_resolves_and_replies_through_the_shared_pump() {
    for ipv4 in [false, true] {
        let mut stack = configured(ipv4);
        let local = stack.ipv6.as_ref().unwrap().address.unwrap().address;
        let mut server = local;
        server[8..].fill(0);
        server[15] = 2;
        let mut ra = advertisement()[54..].to_vec();
        ra.extend_from_slice(&[25, 3, 0, 0, 0, 0, 0, 1]);
        ra.extend_from_slice(&server);
        let pump = |s: &mut NetworkStack, tick| {
            s.advance_control(tick);
            if ipv4 {
                s.pump_passive_rx(tick);
            }
        };
        stack
            .device
            .incoming
            .push_back(icmp(ROUTER, ipv6::ALL_NODES, 255, &ra));
        pump(&mut stack, 204);
        let resolver = stack.ipv6.as_ref().unwrap().resolver(204).unwrap();
        assert_eq!(resolver, server);
        let query = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x05genos\x04test\0\0\x1c\0\x01";
        assert!(stack.start_udp6_async(resolver, 53, query));
        pump(&mut stack, 205);
        let ns = ipv6::parse_frame(stack.device.outgoing.last().unwrap()).unwrap();
        assert_eq!(ns.payload[0], 135);
        assert_eq!(ns.payload[8..24], server);
        let mut na = [0; 32];
        na[0] = 136;
        na[4] = 0x60;
        na[8..24].copy_from_slice(&server);
        na[24..26].copy_from_slice(&[2, 1]);
        na[26..].copy_from_slice(&ROUTER_MAC);
        stack
            .device
            .incoming
            .push_back(icmp(server, local, 255, &na));
        pump(&mut stack, 206);
        pump(&mut stack, 207);
        let sent = ipv6::parse_frame(stack.device.outgoing.last().unwrap()).unwrap();
        assert_eq!(sent.destination, server);
        assert_eq!(&sent.payload[2..4], &53u16.to_be_bytes());
        assert_eq!(&sent.payload[8..], query);
        let mut reply = query.to_vec();
        reply[2..4].copy_from_slice(&[0x81, 0x80]);
        reply[7] = 1;
        reply.extend_from_slice(&[0xc0, 12, 0, 28, 0, 1, 0, 0, 0, 60, 0, 16]);
        reply.extend_from_slice(&server);
        stack
            .device
            .incoming
            .push_back(udp_response(&stack, &reply));
        pump(&mut stack, 208);
        let AsyncUdpProgress::Complete { bytes, len } = stack.poll_udp6_async() else {
            panic!("missing DNS6 response")
        };
        assert_eq!(&bytes[..len], reply);
        pump(&mut stack, 304);
        assert_eq!(stack.ipv6.as_ref().unwrap().resolver(304), None);
        assert!(matches!(stack.poll_udp6_async(), AsyncUdpProgress::Idle));
    }
}
