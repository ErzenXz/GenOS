//! ICMPv6 error delivery for the one bounded UDP owner. No PMTU cache or
//! fragmentation is implied: the caller receives the existing terminal failure.
use super::*;

impl Host {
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
        }
    }
}
