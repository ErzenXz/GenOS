use super::*;

fn advertisement(host: &Host, flags: u8, mac: [u8; 6]) -> Vec<u8> {
    let mut na = [0; 32];
    na[0] = 136;
    na[4] = flags;
    na[8..24].copy_from_slice(&ROUTER);
    na[24..26].copy_from_slice(&[2, 1]);
    na[26..].copy_from_slice(&mac);
    let mut frame = wire(ROUTER, host.link_local, 255, &na);
    frame[6..12].copy_from_slice(&mac);
    frame
}

#[test]
fn router_nud_probes_only_after_use_and_reachable_time_expires_to_stale() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    // The RA establishes STALE; the bootstrap echo's first use enters DELAY.
    assert_eq!(host.neighbor_state(), Some(NeighborState::Delay));
    assert!(host.poll(700, &mut output).is_none());
    let len = host.poll(701, &mut output).unwrap();
    let ns = parse_frame(&output[..len]).unwrap();
    assert_eq!(host.neighbor_state(), Some(NeighborState::Probe));
    assert_eq!(ns.source, host.link_local);
    assert_eq!(ns.destination, ROUTER);
    assert_eq!(ns.hop_limit, 255);
    assert_eq!(&output[..6], &ROUTER_MAC);
    assert_eq!(ns.payload[0], 135);
    assert_eq!(&ns.payload[8..24], &ROUTER);
    assert_eq!(
        &ns.payload[24..],
        &[1, 1, MAC[0], MAC[1], MAC[2], MAC[3], MAC[4], MAC[5]]
    );
    assert!(valid_transport(&ns));
    let na = advertisement(&host, 0xe0, ROUTER_MAC);
    host.receive(&na, 702, &mut output);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Reachable));
    assert!(host.poll(3701, &mut output).is_none());
    assert_eq!(host.neighbor_state(), Some(NeighborState::Reachable));
    assert!(host.poll(3702, &mut output).is_none());
    assert_eq!(host.neighbor_state(), Some(NeighborState::Stale));
    assert!(
        host.poll(9000, &mut output).is_none(),
        "idle STALE must not probe"
    );
    let id = host.start_udp(udp_remote(), b"use", 9001).unwrap();
    host.poll(9001, &mut output).unwrap();
    assert_eq!(host.neighbor_state(), Some(NeighborState::Delay));
    host.cancel_udp(id).unwrap();
    assert!(host.poll(9500, &mut output).is_none());
    assert!(host.poll(9501, &mut output).is_some());
    assert_eq!(host.neighbor_state(), Some(NeighborState::Probe));
}

#[test]
fn probe_budget_short_outputs_and_exhaustion_retire_the_exact_udp_slot() {
    let mut host = configured();
    let mut output = [0xa5; FRAME_CAPACITY];
    for tick in [701, 801, 901] {
        for len in 0..FRAME_CAPACITY {
            assert!(host.poll(tick, &mut output[..len]).is_none());
        }
        let len = host.poll(tick, &mut output).unwrap();
        assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 135);
        assert!(host.poll(tick, &mut output).is_none());
        assert!(host.poll(tick + 99, &mut output).is_none());
    }
    let id = host.start_udp(udp_remote(), b"pending", 1000).unwrap();
    host.poll(1000, &mut output).unwrap();
    let late = advertisement(&host, 0xe0, ROUTER_MAC);
    host.receive(&late, 1001, &mut output);
    assert_eq!(host.state, State::RouterSolicitation);
    assert!(host.route.is_none());
    assert_eq!(host.neighbor_state(), None);
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    assert_eq!(host.udp_progress(id), Err(UdpError::StaleRequest));
    assert_eq!(
        host.start_udp(udp_remote(), b"x", 1001),
        Err(UdpError::NoRoute)
    );
    for tick in [1001, 1401, 1801] {
        let len = host.poll(tick, &mut output).unwrap();
        assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 133);
    }
    assert!(host.poll(2201, &mut output).is_none());
    assert_eq!(host.state, State::Unavailable);
}

#[test]
fn malformed_or_unrelated_advertisements_cannot_confirm_router_reachability() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    host.poll(701, &mut output).unwrap();
    let good = advertisement(&host, 0xe0, ROUTER_MAC);
    for len in 0..good.len() {
        host.receive(&good[..len], 702, &mut output);
        assert_eq!(
            host.neighbor_state(),
            Some(NeighborState::Probe),
            "prefix {len}"
        );
    }
    for pos in [0, 6, 14, 18, 21, 22, 38, 54, 55, 56, 58, 62, 78, 79, 80] {
        let mut bad = good.clone();
        bad[pos] ^= if pos == 14 { 0x10 } else { 1 };
        host.receive(&bad, 702, &mut output);
        assert_eq!(
            host.neighbor_state(),
            Some(NeighborState::Probe),
            "byte {pos}"
        );
    }
    // Checksum-valid wrong target/source/options are still denied.
    for kind in 0..5 {
        let mut body = parse_frame(&good).unwrap().payload.to_vec();
        let mut source = ROUTER;
        match kind {
            0 => body[23] ^= 1,
            1 => source[15] ^= 1,
            2 => body[25] = 0,
            3 => body[26] ^= 2,
            _ => body.extend_from_within(24..32),
        }
        host.receive(&wire(source, host.link_local, 255, &body), 702, &mut output);
        assert_eq!(host.neighbor_state(), Some(NeighborState::Probe));
    }
    // Unsolicited same-MAC advertisements and arbitrary echo/UDP traffic do
    // not claim forward progress. A solicited NA may omit an unchanged MAC.
    host.receive(&advertisement(&host, 0xa0, ROUTER_MAC), 702, &mut output);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Probe));
    let body = &parse_frame(&good).unwrap().payload[..24];
    host.receive(&wire(ROUTER, host.link_local, 255, body), 703, &mut output);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Reachable));
}

#[test]
fn router_mac_override_and_router_bit_loss_have_defined_cleanup() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    host.receive(&advertisement(&host, 0xe0, ROUTER_MAC), 202, &mut output);
    let id = host.start_udp(udp_remote(), b"pending", 203).unwrap();
    host.poll(203, &mut output).unwrap();
    let replacement = [0x52, 0x55, 0, 0, 0, 3];
    let no_override = advertisement(&host, 0xc0, replacement);
    host.receive(&no_override, 204, &mut output);
    assert_eq!(host.route.unwrap().router_mac, ROUTER_MAC);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Stale));
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    host.receive(&no_override, 205, &mut output);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Stale));
    // Unsolicited override changes the MAC but supplies no reachability proof.
    host.receive(&advertisement(&host, 0xa0, replacement), 206, &mut output);
    assert_eq!(host.route.unwrap().router_mac, replacement);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Stale));
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    let id = host.start_udp(udp_remote(), b"new", 207).unwrap();
    let len = host.poll(207, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().next_header, 17);
    assert_eq!(&output[..6], &replacement);
    host.receive(&advertisement(&host, 0x60, replacement), 208, &mut output);
    assert!(
        host.route.is_none(),
        "Router flag loss removes default route"
    );
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
}

#[test]
fn expiry_precedes_neighbor_and_echo_receive_even_without_poll() {
    for router_expiry in [false, true] {
        for tick in [499, 500, 501] {
            let mut host = configured();
            if router_expiry {
                host.route.as_mut().unwrap().router_until = 500;
            } else {
                host.route.as_mut().unwrap().valid_until = 500;
            }
            let target = host.route.unwrap().address;
            let mut output = [0; FRAME_CAPACITY];
            let echo = wire(ROUTER, target, 64, &[128, 0, 0, 0, 1, 2, 3, 4]);
            assert_eq!(host.receive(&echo, tick, &mut output).is_some(), tick < 500);
            let mut ns = [0; 24];
            ns[0] = 135;
            ns[8..].copy_from_slice(&target);
            assert_eq!(
                host.receive(
                    &wire(ROUTER, solicited_node(target), 255, &ns),
                    tick,
                    &mut output
                )
                .is_some(),
                tick < 500
            );
            assert_eq!(host.route.is_some(), tick < 500);
        }
    }
}

#[test]
fn expiry_during_global_dad_restarts_discovery_without_using_tentative_address() {
    let mut host = configured();
    host.state = State::GlobalDad;
    host.pending = true;
    host.route.as_mut().unwrap().valid_until = 202;
    let mut output = [0; FRAME_CAPACITY];
    let len = host.poll(202, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 133);
    assert_eq!(host.state, State::RouterSolicitation);
    assert!(host.route.is_none());
}

#[test]
fn global_dad_conflicts_and_malformed_solicitations_never_publish_a_route() {
    for na in [false, true] {
        let mut host = configured();
        host.state = State::GlobalDad;
        host.pending = true;
        let target = host.route.unwrap().address;
        let mut body = [0; 24];
        body[0] = if na { 136 } else { 135 };
        body[8..].copy_from_slice(&target);
        let destination = if na {
            ALL_NODES
        } else {
            solicited_node(target)
        };
        let source = if na { ROUTER } else { UNSPECIFIED };
        let good = wire(source, destination, 255, &body);
        let mut output = [0; FRAME_CAPACITY];
        for len in 0..good.len() {
            host.receive(&good[..len], 202, &mut output);
            assert_eq!(host.state, State::GlobalDad);
        }
        host.receive(&wire(source, destination, 254, &body), 202, &mut output);
        assert_eq!(host.state, State::GlobalDad);
        if !na {
            let mut bad = body.to_vec();
            bad.extend_from_slice(&[1, 1, ROUTER_MAC[0], ROUTER_MAC[1], 0, 0, 0, 2]);
            host.receive(&wire(source, destination, 255, &bad), 202, &mut output);
            host.receive(&wire(source, ALL_NODES, 255, &body), 202, &mut output);
            assert_eq!(host.state, State::GlobalDad);
        }
        host.receive(&good, 202, &mut output);
        assert_eq!(host.state, State::Duplicate);
        assert!(host.route.is_none());
        assert_eq!(host.neighbor_state(), None);
        assert!(host.poll(10000, &mut output).is_none());
    }
}

#[test]
fn solicited_override_retires_old_udp_and_admission_checks_probe_deadline() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    let id = host.start_udp(udp_remote(), b"old", 202).unwrap();
    host.poll(202, &mut output).unwrap();
    let replacement = [0x52, 0x55, 0, 0, 0, 3];
    host.receive(&advertisement(&host, 0xe0, replacement), 203, &mut output);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Reachable));
    assert_eq!(host.route.unwrap().router_mac, replacement);
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    let id = host.start_udp(udp_remote(), b"new", 204).unwrap();
    host.poll(204, &mut output).unwrap();
    assert_eq!(&output[..6], &replacement);
    host.cancel_udp(id).unwrap();

    let mut host = configured();
    for tick in [701, 801, 901] {
        host.poll(tick, &mut output).unwrap();
    }
    assert!(host.select_source(udp_remote().address, 1000).is_some());
    assert!(host.select_source(udp_remote().address, 1001).is_none());
    assert_eq!(
        host.start_udp(udp_remote(), b"late", 1001),
        Err(UdpError::NoRoute)
    );
    assert_eq!(host.state, State::RouterSolicitation);
    assert!(host.udp.is_none());
}

#[test]
fn extension_order_and_fragment_forms_follow_the_discard_policy() {
    let frame = wire(ROUTER, ALL_NODES, 255, &router_message());
    for headers in [
        vec![0],
        vec![60],
        vec![0, 60],
        vec![0, 0],
        vec![60, 0],
        vec![60, 60],
        vec![0, 60, 60],
    ] {
        let mut extended = frame[..HEADER].to_vec();
        extended[20] = headers[0];
        let size = (frame.len() - HEADER + headers.len() * 8) as u16;
        extended[18..20].copy_from_slice(&size.to_be_bytes());
        for (index, _) in headers.iter().enumerate() {
            extended.extend_from_slice(&[
                headers.get(index + 1).copied().unwrap_or(58),
                0,
                1,
                4,
                0,
                0,
                0,
                0,
            ]);
        }
        extended.extend_from_slice(&frame[HEADER..]);
        assert_eq!(
            route(&extended).is_some(),
            headers == [0] || headers == [60] || headers == [0, 60]
        );
    }
    // Atomic, first, non-first, and final fragments all remain unsupported.
    for offset_flags in [0u16, 1, 8, 9, 0xfff8] {
        let mut fragmented = frame[..HEADER].to_vec();
        fragmented[20] = 44;
        fragmented[18..20].copy_from_slice(&((frame.len() - HEADER + 8) as u16).to_be_bytes());
        fragmented.extend_from_slice(&[58, 0]);
        fragmented.extend_from_slice(&offset_flags.to_be_bytes());
        fragmented.extend_from_slice(&[0, 0, 0, 1]);
        fragmented.extend_from_slice(&frame[HEADER..]);
        assert!(parse_frame(&fragmented).is_none());
    }
}
