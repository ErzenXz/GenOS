//! Numeric endpoint admission for the bounded interactive DNS/echo tools.

pub fn port(bytes: &[u8]) -> Option<u16> {
    if bytes.is_empty() || bytes.len() > 5 {
        return None;
    }
    let mut value = 0u16;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u16::from(byte - b'0'))?;
    }
    (value != 0).then_some(value)
}

/// Exactly four decimal octets; no implicit octal, truncation or DNS lookup.
pub fn ipv4(bytes: &[u8]) -> Option<u32> {
    let mut address = [0; 4];
    let mut parts = bytes.split(|byte| *byte == b'.');
    for octet in &mut address {
        let part = parts.next()?;
        if part.len() > 3 || part.is_empty() {
            return None;
        }
        let mut value = 0u8;
        for &byte in part {
            if !byte.is_ascii_digit() {
                return None;
            }
            value = value.checked_mul(10)?.checked_add(byte - b'0')?;
        }
        *octet = value;
    }
    if parts.next().is_some() || address[0] == 0 || address[0] >= 224 || address == [255; 4] {
        return None;
    }
    Some(u32::from_be_bytes(address))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_endpoints_reject_ambiguous_and_exhausted_input() {
        assert_eq!(ipv4(b"10.0.2.2"), Some(0x0a000202));
        assert_eq!(ipv4(b"192.0.2.254"), Some(0xc00002fe));
        for bytes in [
            b"".as_slice(),
            b"1.2.3",
            b"1.2.3.4.5",
            b"256.2.3.4",
            b"1..3.4",
            b"1.2.3.-1",
            b"1.2.3.4 ",
            b"1.2.3.0000",
            b"0.0.0.0",
            b"224.0.0.1",
            b"255.255.255.255",
        ] {
            assert_eq!(ipv4(bytes), None, "{bytes:?}");
        }
        assert_eq!(port(b"1"), Some(1));
        assert_eq!(port(b"65535"), Some(65535));
        for bytes in [
            b"".as_slice(),
            b"0",
            b"65536",
            b"123456",
            b"-1",
            b"1x",
            b"1 ",
        ] {
            assert_eq!(port(bytes), None);
        }
        assert_eq!(port(b"53"), Some(53));
    }
}
