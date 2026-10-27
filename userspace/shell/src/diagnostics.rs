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

/// Eight lowercase, four-digit groups, without compression. A short output is unchanged.
#[inline(always)]
pub fn format_ipv6(address: &[u8; 16], output: &mut [u8]) -> Option<usize> {
    let output = output.get_mut(..39)?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (index, out) in output.iter_mut().enumerate() {
        *out = if index % 5 == 4 {
            b':'
        } else {
            let nibble = index - index / 5;
            let byte = address[nibble / 2];
            HEX[usize::from(if nibble % 2 == 0 {
                byte >> 4
            } else {
                byte & 15
            })]
        };
    }
    Some(39)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv6_format_is_bounded_and_preserves_every_address_bit() {
        let address = [0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x42];
        let mut output = [b'!'; 40];
        for length in 0..39 {
            assert_eq!(format_ipv6(&address, &mut output[..length]), None);
            assert_eq!(output, [b'!'; 40]);
        }
        assert_eq!(format_ipv6(&address, &mut output), Some(39));
        assert_eq!(&output[..39], b"2001:0db8:0000:0000:0000:0000:0000:0042");
        assert_eq!(output[39], b'!');
        format_ipv6(&[255; 16], &mut output).unwrap();
        assert_eq!(&output[..39], b"ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff");
        format_ipv6(&[0; 16], &mut output).unwrap();
        assert_eq!(&output[..39], b"0000:0000:0000:0000:0000:0000:0000:0000");
    }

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
