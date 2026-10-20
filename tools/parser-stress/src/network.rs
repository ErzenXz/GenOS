//! Network assertions use the same allocation-free admission as the driver and
//! interactive DNS client. No sockets, syscalls or device I/O execute here.
use genos_shell::dns::{self, RecordType};
use kernel::net;

pub fn check_ethernet(bytes: &[u8]) -> bool {
    let Some(frame) = net::parse_ethernet(bytes) else {
        assert!(bytes.len() < net::ETHERNET_HEADER_BYTES);
        return false;
    };
    assert_eq!(frame.destination, bytes[..6]);
    assert_eq!(frame.source, bytes[6..12]);
    assert_eq!(frame.ethertype.to_be_bytes(), bytes[12..14]);
    super::subslice(bytes, frame.payload);
    assert_eq!(frame.payload, &bytes[14..]);
    true
}

pub fn check_arp(bytes: &[u8]) -> bool {
    const SENDER: [u8; 4] = [10, 0, 2, 2];
    const TARGET: [u8; 4] = [10, 0, 2, 15];
    let result = net::parse_arp_reply(bytes, SENDER, TARGET);
    assert_eq!(result, net::parse_arp_reply(bytes, SENDER, TARGET));
    let Some(mac) = result else { return false };
    assert!(check_ethernet(bytes));
    assert_eq!(bytes[12..22], [8, 6, 0, 1, 8, 0, 6, 4, 0, 2]);
    assert_eq!(mac, bytes[22..28]);
    assert_eq!(SENDER, bytes[28..32]);
    assert_eq!(TARGET, bytes[38..42]);
    assert!(net::parse_arp_reply(bytes, [10, 0, 2, 3], TARGET).is_none());
    assert!(net::parse_arp_reply(bytes, SENDER, [10, 0, 2, 16]).is_none());
    assert!(net::parse_arp_reply(&bytes[..41], SENDER, TARGET).is_none());
    true
}

pub fn check_icmp(bytes: &[u8]) -> bool {
    let Some((tag, payload)) = net::parse_icmp_echo_reply(bytes) else {
        return false;
    };
    assert_eq!(bytes[..2], [0, 0]);
    assert_eq!(net::checksum(bytes), 0);
    assert_eq!(tag.to_be_bytes(), bytes[4..8]);
    super::subslice(bytes, payload);
    assert_eq!(payload, &bytes[8..]);
    let mut corrupt = bytes.to_vec();
    corrupt[4] ^= 1;
    assert!(net::parse_icmp_echo_reply(&corrupt).is_none());
    true
}

pub fn check_dns(bytes: &[u8]) -> bool {
    let before = bytes.to_vec();
    let mut accepted = false;
    for (kind, length) in [(RecordType::A, 4), (RecordType::Aaaa, 16)] {
        let result = dns::first_address(bytes, kind);
        assert_eq!(result, dns::first_address(bytes, kind));
        assert_eq!(
            result,
            dns::first_address_for(bytes, b"example.com", 0x4745, kind)
        );
        if let Some(address) = result {
            accepted = true;
            assert!(bytes.len() <= 512);
            assert_eq!(address.len(), length);
            super::subslice(bytes, address);
            assert!(dns::first_address_for(bytes, b"example.com", 0x4744, kind).is_none());
            assert!(dns::first_address_for(bytes, b"foreign.example", 0x4745, kind).is_none());
            // Complete-packet admission rejects any undeclared trailing data.
            let mut trailing = bytes.to_vec();
            trailing.push(0);
            assert!(dns::first_address(&trailing, kind).is_none());
        }
        // Also mutate the query writer's hostname and output capacity. Rejected
        // construction must not publish a partial query into reused output.
        let mut output = [0xa5; 128];
        let capacity = bytes.first().map_or(0, |b| usize::from(*b) % 129);
        let result = dns::query_name(bytes, 0x4745, kind, &mut output[..capacity]);
        if let Some(size) = result {
            assert!(size <= capacity);
            assert_eq!(&output[..2], b"GE");
            assert_eq!(&output[size..], &[0xa5; 128][size..]);
        } else {
            assert_eq!(output, [0xa5; 128]);
        }
    }
    assert_eq!(bytes, before);
    accepted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_network_cases_reject_truncation_corruption_then_reuse() {
        let arp = include_bytes!("../corpus/arp-valid.bin");
        let echo = include_bytes!("../corpus/icmp-valid.bin");
        assert!(check_ethernet(arp));
        assert!(check_arp(arp));
        assert!(check_icmp(echo));
        for length in 0..14 {
            assert!(!check_ethernet(&arp[..length]));
        }
        for length in 0..arp.len() {
            assert!(!check_arp(&arp[..length]));
        }
        for length in 0..echo.len() {
            assert!(!check_icmp(&echo[..length]));
        }
        assert!(!check_arp(include_bytes!(
            "../corpus/arp-wrong-operation.bin"
        )));
        assert!(!check_icmp(include_bytes!("../corpus/icmp-bad-code.bin")));
        assert!(!check_icmp(include_bytes!(
            "../corpus/icmp-bad-checksum.bin"
        )));
        assert!(check_arp(arp));
        assert!(check_icmp(echo));
    }

    #[test]
    fn retained_dns_cases_cover_budgets_pointer_cycles_and_reuse() {
        for valid in [
            include_bytes!("../corpus/dns-a-valid.bin").as_slice(),
            include_bytes!("../corpus/dns-aaaa-valid.bin").as_slice(),
        ] {
            assert!(check_dns(valid));
            for length in 0..valid.len() {
                assert!(!check_dns(&valid[..length]));
            }
            for invalid in [
                include_bytes!("../corpus/dns-pointer-cycle.bin").as_slice(),
                include_bytes!("../corpus/dns-record-exhaustion.bin").as_slice(),
                include_bytes!("../corpus/dns-payload-exhaustion.bin").as_slice(),
                include_bytes!("../corpus/dns-trailing-record.bin").as_slice(),
            ] {
                assert!(!check_dns(invalid));
                assert!(check_dns(valid));
            }
        }
    }
}
