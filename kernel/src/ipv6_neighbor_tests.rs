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
                host.address.as_mut().unwrap().valid_until = 500;
            }
            let target = host.address.unwrap().address;
            let mut output = [0; FRAME_CAPACITY];
            let echo = wire(ROUTER, target, 64, &[128, 0, 0, 0, 1, 2, 3, 4]);
            // Router expiry removes routing authority, not a still-valid
            // local address. Address expiry must still precede both replies.
            let owns_address = router_expiry || tick < 500;
            assert_eq!(
                host.receive(&echo, tick, &mut output).is_some(),
                owns_address
            );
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
                owns_address
            );
            assert_eq!(host.route.is_some(), !router_expiry || tick < 500);
            assert_eq!(host.address.is_some(), owns_address);
            assert_eq!(
                host.select_source(udp_remote().address, tick).is_some(),
                tick < 500
            );
        }
    }
}

#[test]
fn expiry_during_global_dad_restarts_discovery_without_using_tentative_address() {
    let mut host = configured();
    host.state = State::GlobalDad;
    host.pending = true;
    host.address.as_mut().unwrap().valid_until = 202;
    let mut output = [0; FRAME_CAPACITY];
    let len = host.poll(202, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 133);
    assert_eq!(host.state, State::RouterSolicitation);
    assert!(host.address.is_none());
    assert_eq!(host.route.unwrap().router, ROUTER);
}

#[test]
fn global_dad_conflicts_and_malformed_solicitations_never_publish_a_route() {
    for na in [false, true] {
        let mut host = configured();
        host.state = State::GlobalDad;
        host.pending = true;
        let target = host.address.unwrap().address;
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

#[test]
fn live_ra_renews_without_repeating_dad_or_confirming_reachability() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    let id = host.start_udp(udp_remote(), b"query", 202).unwrap();
    host.poll(202, &mut output).unwrap();
    let original = host.address.unwrap().address;
    let mut ra = router_message();
    ra[6..8].copy_from_slice(&4000u16.to_be_bytes());
    ra[28..32].copy_from_slice(&10_000u32.to_be_bytes());
    ra[32..36].copy_from_slice(&8000u32.to_be_bytes());
    ra.extend_from_slice(&[5, 1, 0, 0, 0, 0, 5, 220]); // MTU 1500
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 203, &mut output);
    assert_eq!(host.state, State::Ready);
    assert_eq!(host.address.unwrap().address, original);
    assert_eq!(host.address.unwrap().valid_until, 1_000_203);
    assert_eq!(host.address.unwrap().preferred_until, 800_203);
    assert_eq!(host.route.unwrap().router_until, 400_203);
    assert_eq!(host.route.unwrap().mtu, 1500);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Delay));
    assert!(!host.pending);
    assert!(host.poll(204, &mut output).is_none());
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    // Missing SLLA/PIO/MTU is a router-only refresh, preserving other settings.
    let previous_address = host.address;
    host.receive(
        &wire(ROUTER, host.link_local, 255, &ra[..16]),
        205,
        &mut output,
    );
    assert_eq!(host.route.unwrap().router_until, 400_205);
    assert_eq!(host.route.unwrap().mtu, 1500);
    assert_eq!(host.address, previous_address);
    host.receive(&udp_reply(&host, udp_remote(), b"answer"), 206, &mut output);
    assert!(matches!(
        host.udp_progress(id),
        Ok(UdpProgress::Complete { len: 6, .. })
    ));
}

#[test]
fn malformed_live_ra_is_atomic_including_duplicates_and_trailing_options() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    let id = host.start_udp(udp_remote(), b"pending", 202).unwrap();
    host.poll(202, &mut output).unwrap();
    let original_route = host.route;
    let original_address = host.address;
    let mut ra = router_message();
    ra[6..8].copy_from_slice(&7000u16.to_be_bytes());
    ra[8..12].copy_from_slice(&1200u32.to_be_bytes());
    ra[12..16].copy_from_slice(&2000u32.to_be_bytes());
    let good = wire(ROUTER, ALL_NODES, 255, &ra);
    for len in 0..good.len() {
        host.receive(&good[..len], 203, &mut output);
        assert_eq!(host.route, original_route, "prefix {len}");
        assert_eq!(host.address, original_address);
    }
    for kind in 0..8 {
        let mut bad = ra.clone();
        let mut source = ROUTER;
        let mut hop = 255;
        match kind {
            0 => bad.extend_from_slice(&[99, 0]),
            1 => bad.extend_from_within(16..24), // Duplicate SLLA
            2 => bad.extend_from_within(24..56), // Duplicate supported PIO
            3 => bad.extend_from_slice(&[5, 1, 0, 0, 0, 0, 5, 0, 5, 1, 0, 0, 0, 0, 5, 0]),
            4 => bad[32..36].copy_from_slice(&7200u32.to_be_bytes()),
            5 => bad[18] ^= 2,
            6 => source[15] += 1, // Valid, but a different live router
            _ => hop = 254,
        }
        host.receive(&wire(source, ALL_NODES, hop, &bad), 203, &mut output);
        assert_eq!(host.route, original_route, "case {kind}");
        assert_eq!(host.address, original_address);
        assert_eq!(host.reachable_ticks, 3000);
        assert_eq!(host.retrans_ticks, 100);
        assert_eq!(host.neighbor_state(), Some(NeighborState::Delay));
        assert_eq!(host.udp_progress(id), Ok(UdpProgress::Pending));
    }
    host.cancel_udp(id).unwrap();
    assert!(host.udp.is_none());
}

#[test]
fn zero_router_lifetime_retains_local_address_and_recovery_skips_completed_dad() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    let lease = host.address;
    let id = host.start_udp(udp_remote(), b"pending", 202).unwrap();
    host.poll(202, &mut output).unwrap();
    let mut ra = router_message();
    ra[6..8].fill(0);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra[..16]), 203, &mut output);
    assert!(host.route.is_none());
    assert_eq!(host.neighbor_state(), None);
    assert_eq!(host.address, lease);
    assert_eq!(host.state, State::RouterSolicitation);
    assert!(host.owns_address(lease.unwrap().address, 203));
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    assert_eq!(
        host.start_udp(udp_remote(), b"denied", 204),
        Err(UdpError::NoRoute)
    );
    for tick in [204, 604, 1004] {
        let len = host.poll(tick, &mut output).unwrap();
        assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 133);
    }
    host.poll(1404, &mut output);
    assert_eq!(host.state, State::Unavailable);
    assert!(host.owns_address(lease.unwrap().address, 1404));
    // A new resolved router can recover even after bounded RS exhaustion.
    ra[6..8].copy_from_slice(&1800u16.to_be_bytes());
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra[..24]), 1405, &mut output);
    assert_eq!(host.state, State::Ready);
    assert_eq!(host.address, lease);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Stale));
    let len = host.poll(1405, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 128);
    let next = host.start_udp(udp_remote(), b"new", 1406).unwrap();
    assert_eq!(host.cancel_udp(id), Err(UdpError::StaleRequest));
    host.cancel_udp(next).unwrap();
}

#[test]
fn address_expiry_retains_router_and_link_local_udp_but_retires_global_work() {
    for link_local in [false, true] {
        let mut host = configured();
        let mut output = [0; FRAME_CAPACITY];
        let old = host.address.unwrap().address;
        host.address.as_mut().unwrap().valid_until = 205;
        let remote = if link_local {
            UdpEndpoint {
                address: ROUTER,
                port: 53,
            }
        } else {
            udp_remote()
        };
        let id = host.start_udp(remote, b"query", 202).unwrap();
        host.poll(202, &mut output).unwrap();
        host.poll(205, &mut output).unwrap(); // bounded solicitation
        assert!(host.address.is_none());
        assert!(!host.owns_address(old, 205));
        assert_eq!(host.route.unwrap().router, ROUTER);
        assert_eq!(host.select_source(ROUTER, 205), Some(host.link_local));
        assert_eq!(host.select_source(udp_remote().address, 205), None);
        assert_eq!(
            host.udp_progress(id),
            Ok(if link_local {
                UdpProgress::Pending
            } else {
                UdpProgress::Failed
            })
        );
        if link_local {
            host.cancel_udp(id).unwrap();
        }
        let next = host
            .start_udp(
                UdpEndpoint {
                    address: ROUTER,
                    port: 53,
                },
                b"local",
                206,
            )
            .unwrap();
        host.cancel_udp(next).unwrap();
        // Address reacquisition requires a fresh global DAD, preserving router state.
        host.receive(
            &wire(ROUTER, ALL_NODES, 255, &router_message()),
            207,
            &mut output,
        );
        assert_eq!(host.state, State::GlobalDad);
        assert!(!host.owns_address(old, 207));
        let len = host.poll(207, &mut output).unwrap();
        assert_eq!(parse_frame(&output[..len]).unwrap().source, UNSPECIFIED);
        assert!(host.poll(306, &mut output).is_none());
        host.poll(307, &mut output).unwrap();
        assert_eq!(host.state, State::Ready);
        assert!(host.owns_address(old, 307));
    }
}

#[test]
fn unauthenticated_prefix_deprecation_obeys_two_hour_valid_lifetime_rule() {
    for (remaining, advertised, expected) in [
        (1_000_000, 0, 720_000),
        (300_000, 0, 300_000),
        (300_000, 4000, 400_000),
        (1_000_000, 8000, 800_000),
        (720_000, 7200, 720_000),
        (720_001, 7200, 720_000),
    ] {
        let mut host = configured();
        let mut output = [0; FRAME_CAPACITY];
        host.address.as_mut().unwrap().valid_until = 203 + remaining;
        let id = host.start_udp(udp_remote(), b"query", 202).unwrap();
        host.poll(202, &mut output).unwrap();
        let mut ra = router_message();
        ra[28..32].copy_from_slice(&(advertised as u32).to_be_bytes());
        ra[32..36].fill(0); // immediately deprecated, still valid
        host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 203, &mut output);
        assert_eq!(host.address.unwrap().valid_until, 203 + expected);
        assert_eq!(host.address.unwrap().preferred_until, 203);
        assert_eq!(host.select_source(udp_remote().address, 203), None);
        assert_eq!(host.select_source(ROUTER, 203), Some(host.link_local));
        host.receive(&udp_reply(&host, udp_remote(), b"reply"), 204, &mut output);
        assert!(matches!(
            host.udp_progress(id),
            Ok(UdpProgress::Complete { len: 5, .. })
        ));
    }
}

#[test]
fn advertised_timers_round_up_preserve_zero_and_ignore_excess_reachable_time() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    let mut ra = router_message();
    ra[8..12].copy_from_slice(&101u32.to_be_bytes());
    ra[12..16].copy_from_slice(&21u32.to_be_bytes());
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra[..24]), 202, &mut output);
    assert_eq!(host.reachable_ticks, 11);
    assert_eq!(host.retrans_ticks, 3);
    host.receive(&advertisement(&host, 0xe0, ROUTER_MAC), 203, &mut output);
    assert!(host.poll(213, &mut output).is_none());
    assert_eq!(host.neighbor_state(), Some(NeighborState::Reachable));
    host.poll(214, &mut output);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Stale));
    let id = host.start_udp(udp_remote(), b"use", 215).unwrap();
    host.poll(215, &mut output).unwrap();
    host.cancel_udp(id).unwrap();
    for tick in [715, 718, 721] {
        let len = host.poll(tick, &mut output).unwrap();
        assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 135);
        assert!(host.poll(tick + 2, &mut output).is_none());
    }
    host.poll(724, &mut output).unwrap();
    assert!(host.route.is_none());
    assert!(host.address.is_some());
    ra[8..12].copy_from_slice(&3_600_001u32.to_be_bytes());
    ra[12..16].fill(0);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra[..24]), 725, &mut output);
    assert_eq!(host.reachable_ticks, 11);
    assert_eq!(host.retrans_ticks, 3);
    ra[8..12].fill(0);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra[..24]), 726, &mut output);
    assert_eq!(host.reachable_ticks, 11);
    ra[8..12].copy_from_slice(&3_600_000u32.to_be_bytes());
    ra[12..16].copy_from_slice(&u32::MAX.to_be_bytes());
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra[..24]), 727, &mut output);
    assert_eq!(host.reachable_ticks, 360_000);
    assert_eq!(host.retrans_ticks, u64::from(u32::MAX).div_ceil(10));
}

#[test]
fn ra_during_dad_preserves_deadline_and_terminal_duplicate_never_recovers() {
    let mut host = Host::new(MAC, 0);
    let mut output = [0; FRAME_CAPACITY];
    host.poll(0, &mut output).unwrap();
    host.poll(100, &mut output).unwrap();
    let mut ra = router_message();
    ra[12..16].copy_from_slice(&1231u32.to_be_bytes());
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 101, &mut output);
    host.poll(101, &mut output).unwrap();
    assert_eq!(host.deadline, 225);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 224, &mut output);
    assert!(!host.pending);
    assert_eq!(host.deadline, 225);
    assert!(!host.owns_address(host.address.unwrap().address, 224));
    assert!(host.poll(224, &mut output).is_none());
    host.poll(225, &mut output).unwrap();
    assert_eq!(host.state, State::Ready);
    host.state = State::Duplicate;
    host.route = None;
    host.address = None;
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 226, &mut output);
    assert_eq!(host.state, State::Duplicate);
    assert!(host.address.is_none());
    assert!(host.route.is_none());
}

#[test]
fn live_ra_mac_replacement_retires_pinned_work_and_cannot_claim_reachable() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    let id = host.start_udp(udp_remote(), b"old", 202).unwrap();
    host.poll(202, &mut output).unwrap();
    host.receive(&advertisement(&host, 0xe0, ROUTER_MAC), 203, &mut output);
    let replacement = [0x52, 0x55, 0, 0, 0, 3];
    let mut ra = router_message();
    ra[18..24].copy_from_slice(&replacement);
    let mut frame = wire(ROUTER, ALL_NODES, 255, &ra);
    frame[6..12].copy_from_slice(&replacement);
    host.receive(&frame, 204, &mut output);
    assert_eq!(host.route.unwrap().router_mac, replacement);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Stale));
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    let next = host.start_udp(udp_remote(), b"new", 205).unwrap();
    host.poll(205, &mut output).unwrap();
    assert_eq!(&output[..6], &replacement);
    host.cancel_udp(next).unwrap();
}

#[test]
fn renewal_at_router_expiry_never_rescues_the_retired_udp_transaction() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    host.route.as_mut().unwrap().router_until = 203;
    let id = host.start_udp(udp_remote(), b"expired", 202).unwrap();
    host.poll(202, &mut output).unwrap();
    host.receive(
        &wire(ROUTER, ALL_NODES, 255, &router_message()),
        203,
        &mut output,
    );
    assert_eq!(host.state, State::Ready);
    assert_eq!(host.neighbor_state(), Some(NeighborState::Stale));
    assert_eq!(host.udp_progress(id), Ok(UdpProgress::Failed));
    let next = host.start_udp(udp_remote(), b"fresh", 204).unwrap();
    assert_eq!(host.cancel_udp(id), Err(UdpError::StaleRequest));
    host.cancel_udp(next).unwrap();
}

#[test]
fn address_capacity_retains_valid_prefix_until_expiry_and_saturates_deadlines() {
    let mut host = configured();
    let mut output = [0; FRAME_CAPACITY];
    let original = host.address.unwrap();
    let mut ra = router_message();
    ra[41] ^= 1;
    for tick in 202..302 {
        host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), tick, &mut output);
        assert_eq!(host.address, Some(original));
        assert_eq!(host.state, State::Ready);
    }
    host.address.as_mut().unwrap().valid_until = 302;
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 302, &mut output);
    assert_ne!(host.address.unwrap().address, original.address);
    assert_eq!(host.state, State::GlobalDad);
    assert!(!host.address_ready);
    // Infinite PIO lifetimes and near-overflow clocks do not wrap.
    ra[28..36].fill(0xff);
    host.receive(
        &wire(ROUTER, ALL_NODES, 255, &ra),
        u64::MAX - 1000,
        &mut output,
    );
    assert_eq!(host.address.unwrap().valid_until, u64::MAX);
    assert_eq!(host.address.unwrap().preferred_until, u64::MAX);
    assert_eq!(host.route.unwrap().router_until, u64::MAX);
}

#[test]
fn initial_prefix_without_default_router_completes_dad_and_stays_locally_usable() {
    let mut host = Host::new(MAC, 0);
    let mut output = [0; FRAME_CAPACITY];
    host.poll(0, &mut output).unwrap();
    host.poll(100, &mut output).unwrap();
    let mut ra = router_message();
    ra[6..8].fill(0);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 101, &mut output);
    assert_eq!(host.state, State::GlobalDad);
    assert!(host.route.is_none());
    let address = host.address.unwrap().address;
    let len = host.poll(101, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().source, UNSPECIFIED);
    assert!(!host.owns_address(address, 200));
    let len = host.poll(201, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 133);
    assert!(host.owns_address(address, 201));
    assert_eq!(host.select_source(udp_remote().address, 201), None);
    let len = host
        .receive(
            &wire(ROUTER, address, 64, &[128, 0, 0, 0, 1, 2, 3, 4]),
            202,
            &mut output,
        )
        .unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 129);
    ra[6..8].copy_from_slice(&1800u16.to_be_bytes());
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra[..24]), 203, &mut output);
    assert_eq!(host.state, State::Ready);
    assert!(host.select_source(udp_remote().address, 203).is_some());
}

#[test]
fn initial_deprecated_address_never_starts_bootstrap_echo_and_router_loss_keeps_dad() {
    let mut host = Host::new(MAC, 0);
    let mut output = [0; FRAME_CAPACITY];
    host.poll(0, &mut output).unwrap();
    host.poll(100, &mut output).unwrap();
    let mut ra = router_message();
    ra[32..36].fill(0);
    host.receive(&wire(ROUTER, ALL_NODES, 255, &ra), 101, &mut output);
    host.poll(101, &mut output).unwrap();
    host.poll(201, &mut output);
    assert_eq!(host.state, State::Ready);
    assert!(!host.echo_sent);
    assert!(host.poll(202, &mut output).is_none());
    assert_eq!(host.select_source(udp_remote().address, 202), None);
    assert_eq!(host.select_source(ROUTER, 202), Some(host.link_local));
    // A new tentative prefix's address DAD survives independent router expiry.
    let mut host = Host::new(MAC, 0);
    host.poll(0, &mut output).unwrap();
    host.poll(100, &mut output).unwrap();
    host.receive(
        &wire(ROUTER, ALL_NODES, 255, &router_message()),
        101,
        &mut output,
    );
    host.poll(101, &mut output).unwrap();
    host.route.as_mut().unwrap().router_until = 150;
    assert!(host.poll(150, &mut output).is_none());
    assert_eq!(host.state, State::GlobalDad);
    assert!(!host.address_ready);
    assert!(host.route.is_none());
    let len = host.poll(201, &mut output).unwrap();
    assert_eq!(parse_frame(&output[..len]).unwrap().payload[0], 133);
    assert!(host.address_ready);
    assert!(host.owns_address(host.address.unwrap().address, 201));
}
