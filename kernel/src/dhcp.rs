//! Allocation-free DHCP reply admission for the bounded IPv4 client.
//! Options in overloaded BOOTP fields and concatenated duplicate options are
//! unsupported. Rejection publishes no partial configuration or parser state.

/// Largest DHCP payload in an unfragmented 1500-byte IPv4/UDP datagram.
pub const MAX_PAYLOAD: usize = 1472;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DhcpConfig {
    pub address: [u8; 4],
    pub subnet: [u8; 4],
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
    pub server: [u8; 4],
}

/// Admit an Ethernet BOOTREPLY for an outstanding OFFER (2) or ACK (5).
/// This does not validate client MAC or bind ACK to OFFER server/address. Recognized
/// options must have valid lengths and occur once; an END option is required.
pub fn parse(payload: &[u8], xid: u32, expected_type: u8) -> Option<DhcpConfig> {
    if !(241..=MAX_PAYLOAD).contains(&payload.len())
        || !matches!(expected_type, 2 | 5)
        || payload[..3] != [2, 1, 6]
        || payload[4..8] != xid.to_be_bytes()
        || payload[236..240] != [99, 130, 83, 99]
    {
        return None;
    }
    let mut config = DhcpConfig {
        address: payload[16..20].try_into().ok()?,
        subnet: [255, 255, 255, 0],
        gateway: [0; 4],
        dns: [0; 4],
        server: [0; 4],
    };
    let mut seen = 0u8;
    let mut cursor = 240;
    while cursor < payload.len() {
        let kind = payload[cursor];
        cursor += 1;
        if kind == 255 {
            return (seen & 0x1e == 0x1e
                && config.address != [0; 4]
                && config.gateway != [0; 4]
                && config.dns != [0; 4]
                && config.server != [0; 4])
                .then_some(config);
        }
        if kind == 0 {
            continue;
        }
        let len = usize::from(*payload.get(cursor)?);
        cursor += 1;
        let end = cursor.checked_add(len)?;
        let value = payload.get(cursor..end)?;
        let bit = match kind {
            1 => 1,
            3 => 2,
            6 => 4,
            53 => 8,
            54 => 16,
            52 => return None, // Option overload is outside this client's format.
            _ => 0,
        };
        if seen & bit != 0 {
            return None;
        }
        seen |= bit;
        match kind {
            1 => config.subnet = value.try_into().ok()?,
            3 | 6 => {
                if len == 0 || !len.is_multiple_of(4) {
                    return None;
                }
                let address = value[..4].try_into().ok()?;
                if kind == 3 {
                    config.gateway = address;
                } else {
                    config.dns = address;
                }
            }
            53 if value != [expected_type] => return None,
            54 => config.server = value.try_into().ok()?,
            _ => {}
        }
        cursor = end;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &[u8] = include_bytes!("../../tools/parser-stress/corpus/dhcp-valid.bin");

    #[test]
    fn reply_and_every_truncated_prefix() {
        let config = parse(VALID, 0x47454e53, 2).unwrap();
        assert_eq!(config.address, [10, 0, 2, 15]);
        for end in 0..VALID.len() {
            assert_eq!(parse(&VALID[..end], 0x47454e53, 2), None);
        }
        assert_eq!(parse(VALID, 0, 2), None);
        assert_eq!(parse(VALID, 0x47454e53, 5), None);
        assert_eq!(parse(VALID, 0x47454e53, 0), None);
    }

    #[test]
    fn retained_malformed_options() {
        let expected = parse(VALID, 0x47454e53, 2).unwrap();
        for bytes in [
            &include_bytes!("../../tools/parser-stress/corpus/dhcp-missing-end.bin")[..],
            &include_bytes!("../../tools/parser-stress/corpus/dhcp-duplicate-type.bin")[..],
            &include_bytes!("../../tools/parser-stress/corpus/dhcp-router-tail.bin")[..],
            &include_bytes!("../../tools/parser-stress/corpus/dhcp-bad-hardware.bin")[..],
        ] {
            assert_eq!(parse(bytes, 0x47454e53, 2), None);
            // No state survives a rejection: the next valid reply is identical.
            assert_eq!(parse(VALID, 0x47454e53, 2), Some(expected));
        }
    }

    #[test]
    fn ack_unknown_options_and_invalid_recognized_lengths() {
        let mut ack = VALID.to_vec();
        ack[242] = 5;
        assert!(parse(&ack, 0x47454e53, 5).is_some());
        let expected = parse(VALID, 0x47454e53, 2);
        for option in [&[0][..], &[200, 2, 1, 2], &[1, 4, 255, 255, 255, 0]] {
            let mut bytes = VALID[..VALID.len() - 1].to_vec();
            bytes.extend_from_slice(option);
            bytes.push(255);
            assert_eq!(parse(&bytes, 0x47454e53, 2), expected);
        }
        for option in [&[1, 3, 255, 255, 255][..], &[52, 1, 1], &[200, 255]] {
            let mut bytes = VALID[..VALID.len() - 1].to_vec();
            bytes.extend_from_slice(option);
            bytes.push(255);
            assert_eq!(parse(&bytes, 0x47454e53, 2), None);
        }
    }

    #[test]
    fn option_budget_and_reuse() {
        let mut bytes = [0u8; MAX_PAYLOAD + 1];
        bytes[..VALID.len() - 1].copy_from_slice(&VALID[..VALID.len() - 1]);
        bytes[MAX_PAYLOAD - 1] = 255;
        let expected = parse(VALID, 0x47454e53, 2);
        assert_eq!(parse(&bytes[..MAX_PAYLOAD], 0x47454e53, 2), expected);
        assert_eq!(parse(&bytes, 0x47454e53, 2), None);
        bytes[MAX_PAYLOAD - 1] = 0;
        assert_eq!(parse(&bytes[..MAX_PAYLOAD], 0x47454e53, 2), None);
        assert_eq!(parse(VALID, 0x47454e53, 2), expected);
    }
}
