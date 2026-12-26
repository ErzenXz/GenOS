//! Exact UDP error delivery, one path estimate and bounded port errors.
use super::*;

pub(super) struct Path {
    source: Address,
    destination: Address,
    mac: [u8; 6],
    mtu: u16,
    until: u64,
}

impl Host {
    /// Never raise the interface limit from an ICMP message. Permit a fresh
    /// estimate after ten minutes, or immediately on next-hop/source change.
    pub fn path_mtu(&self, source: Address, destination: Address, mac: [u8; 6], tick: u64) -> u16 {
        let link = self.route.map_or(1280, |r| r.mtu);
        self.pmtu
            .as_ref()
            .filter(|p| {
                tick < p.until && p.source == source && p.destination == destination && p.mac == mac
            })
            .map_or(link, |p| p.mtu.min(link))
    }

    /// Only checksum-validated UDP reaches here. Suppress multicast, nonlocal
    /// destinations, ambiguous return paths and packets from our own address.
    pub(super) fn port_unreachable(
        &mut self,
        frame: &[u8],
        packet: &Packet<'_>,
        tick: u64,
        out: &mut [u8],
    ) -> Option<usize> {
        if tick < self.error_after
            || !self.owns_address(packet.destination, tick)
            || !udp_unicast(packet.source)
            || self.owns_address(packet.source, tick)
            || packet.payload[..2] == [0; 2]
            || packet.payload[2..4] == [0; 2]
            || (!self.on_link(packet.source, tick)
                && !self
                    .route
                    .is_some_and(|r| r.router_mac == packet.source_mac))
        {
            return None;
        }
        // RFC 4443: include the invoking IPv6 packet (including supported
        // extensions, excluding Ethernet padding) up to the minimum MTU.
        let original = 40 + usize::from(u16::from_be_bytes([frame[18], frame[19]]));
        let quote = original.min(1280 - 40 - 8);
        let mut body = [0; 1280 - 40];
        body[0] = 1;
        body[1] = 4;
        body[8..8 + quote].copy_from_slice(&frame[14..14 + quote]);
        let len = write_icmp(
            out,
            self.mac,
            packet.source_mac,
            packet.destination,
            packet.source,
            64,
            &body[..8 + quote],
        )?;
        self.error_after = tick.saturating_add(TICKS_PER_SECOND);
        Some(len)
    }

    pub(super) fn receive_udp_error(&mut self, packet: &Packet<'_>, tick: u64) {
        self.expire_udp(tick);
        if !self.udp_route_live(tick) || packet.source == UNSPECIFIED {
            return;
        }
        let Some(exchange) = self.udp.as_mut() else {
            return;
        };
        let body = packet.payload;
        if exchange.result.is_some()
            || exchange.attempts == 0
            || packet.destination != exchange.local.address
            || packet.source_mac != exchange.mac
            || body.len() < 8
        {
            return;
        }
        let quoted = &body[8..];
        // Every emitted UDP datagram fits wholly inside an ICMPv6 minimum-MTU
        // error. Require the complete original, including its checksum/payload;
        // partial quotes and ICMP extensions are outside this bounded profile.
        let original_len = 48 + exchange.len;
        let supported = match (body[0], body[1]) {
            (1, 0..=6) | (3, 0..=1) => true,
            (2, 0) => body[4..8] != [0; 4],
            (4, 0..=2) => u32::from_be_bytes(body[4..8].try_into().unwrap()) < original_len as u32,
            _ => false,
        };
        if !supported || quoted.len() != original_len || quoted[0] >> 4 != 6 {
            return;
        }
        // Traffic class/flow label and hop limit may change en route. The
        // addresses, next header, length and entire UDP datagram must match.
        let mut original = [0; HEADER + 8 + UDP_CAPACITY];
        let Some(len) = udp::write_udp(
            &mut original,
            self.mac,
            exchange.mac,
            exchange.local,
            exchange.remote,
            &exchange.bytes[..exchange.len],
        ) else {
            return;
        };
        if quoted[4..7] == original[18..21] && quoted[8..] == original[22..len] {
            exchange.result = Some(false);
            if body[0] == 2 {
                let reported = u32::from_be_bytes(body[4..8].try_into().unwrap());
                let source = exchange.local.address;
                let destination = exchange.remote.address;
                let mac = exchange.mac;
                if reported >= 1280
                    && reported < u32::from(self.path_mtu(source, destination, mac, tick))
                {
                    self.pmtu = Some(Path {
                        source,
                        destination,
                        mac,
                        mtu: reported as u16,
                        until: tick.saturating_add(600 * TICKS_PER_SECOND),
                    });
                }
            }
        }
    }
}
