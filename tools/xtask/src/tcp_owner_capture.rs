//! Validate the QEMU Ethernet capture, including simultaneous owner traffic.
use std::collections::BTreeSet;

type Flow = ([u8; 4], u16, [u8; 4], u16);

pub fn verify(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 24
        || bytes[..4] != [0xd4, 0xc3, 0xb2, 0xa1]
        || bytes[20..24] != 1u32.to_le_bytes()
    {
        return Err("cross-owner capture must be little-endian Ethernet PCAP".into());
    }
    let mut offset = 24;
    let mut pending = BTreeSet::<Flow>::new();
    let mut shell = BTreeSet::<Flow>::new();
    let mut child = BTreeSet::<Flow>::new();
    let mut overlap = false;
    let mut shell_payload = false;
    let mut child_payload = false;
    let mut child_prefix = BTreeSet::<Flow>::new();
    let mut fragmented_child = BTreeSet::<Flow>::new();
    while offset < bytes.len() {
        let header = bytes
            .get(offset..offset + 16)
            .ok_or("truncated PCAP record")?;
        let len = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
        let original = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
        if len != original || len > 1518 {
            return Err("truncated/oversized PCAP frame".into());
        }
        offset += 16;
        let frame = bytes
            .get(offset..offset + len)
            .ok_or("truncated PCAP frame")?;
        offset += len;
        if frame.len() < 34 || frame[12..14] != [8, 0] {
            continue;
        }
        let ip = &frame[14..];
        let ihl = (ip[0] & 15) as usize * 4;
        let total = u16::from_be_bytes([ip[2], ip[3]]) as usize;
        if ip[0] >> 4 != 4 || ihl < 20 || total < ihl || total > ip.len() {
            return Err("invalid captured IPv4 length".into());
        }
        if ip[9] != 6 || u16::from_be_bytes([ip[6], ip[7]]) & 0x3fff != 0 {
            continue;
        }
        let tcp = &ip[ihl..total];
        if tcp.len() < 20 {
            return Err("truncated captured TCP".into());
        }
        let thl = (tcp[12] >> 4) as usize * 4;
        if thl < 20 || thl > tcp.len() {
            return Err("invalid captured TCP length".into());
        }
        let source: [u8; 4] = ip[12..16].try_into().unwrap();
        let destination: [u8; 4] = ip[16..20].try_into().unwrap();
        let sport = u16::from_be_bytes([tcp[0], tcp[1]]);
        let dport = u16::from_be_bytes([tcp[2], tcp[3]]);
        let (port, flow, outgoing) = if sport == 18081 || sport == 18082 {
            (sport, (source, sport, destination, dport), true)
        } else if dport == 18081 || dport == 18082 {
            (dport, (destination, dport, source, sport), false)
        } else {
            continue;
        };
        let flows = if port == 18081 {
            &mut shell
        } else {
            &mut child
        };
        let flags = tcp[13];
        if outgoing && flags & 0x12 == 0x12 {
            pending.insert(flow);
        }
        if !outgoing && flags & 0x12 == 0x10 && pending.remove(&flow) {
            flows.insert(flow);
        }
        let payload = &tcp[thl..];
        if !outgoing && port == 18082 && payload == b"GENOS_OW" && child.contains(&flow) {
            child_prefix.insert(flow);
        }
        if !outgoing && port == 18082 && payload == b"NER_CHILD" && child_prefix.contains(&flow) {
            fragmented_child.insert(flow);
        }
        if outgoing && port == 18081 && payload.starts_with(b"GENOS_PONG") {
            shell_payload = true;
        }
        if outgoing && port == 18082 && payload == b"GENOS_OWNER_CHILD" {
            child_payload = true;
            overlap |=
                child.contains(&flow) && fragmented_child.contains(&flow) && !shell.is_empty();
        }
        if flags & 5 != 0 {
            pending.remove(&flow);
            child_prefix.remove(&flow);
            fragmented_child.remove(&flow);
            if port == 18081 {
                shell.remove(&flow);
            } else {
                child.remove(&flow);
            }
        }
    }
    if !shell_payload || !child_payload || !overlap {
        return Err(format!("cross-owner capture witnesses missing: shell={shell_payload} child={child_payload} overlapping={overlap}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn append(bytes: &mut Vec<u8>, port: u16, flags: u8, payload: &[u8]) {
        let mut frame = vec![0u8; 54 + payload.len()];
        frame[12..14].copy_from_slice(&[8, 0]);
        frame[14] = 0x45;
        frame[16..18].copy_from_slice(&((40 + payload.len()) as u16).to_be_bytes());
        frame[23] = 6;
        frame[26..30].copy_from_slice(&[10, 0, 2, 15]);
        frame[30..34].copy_from_slice(&[10, 0, 2, 2]);
        frame[34..36].copy_from_slice(&port.to_be_bytes());
        frame[36..38].copy_from_slice(&40000u16.to_be_bytes());
        frame[46] = 0x50;
        frame[47] = flags;
        frame[54..].copy_from_slice(payload);
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        bytes.extend(frame);
    }
    fn incoming(bytes: &mut Vec<u8>, port: u16, payload: &[u8]) {
        let offset = bytes.len() + 16;
        append(bytes, port, 0x10, payload);
        let frame = &mut bytes[offset..];
        for index in 0..4 {
            frame.swap(26 + index, 30 + index);
        }
        for index in 0..2 {
            frame.swap(34 + index, 36 + index);
        }
    }
    fn capture(close_shell: bool) -> Vec<u8> {
        let mut bytes = vec![0; 24];
        bytes[..4].copy_from_slice(&[0xd4, 0xc3, 0xb2, 0xa1]);
        bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        append(&mut bytes, 18081, 0x12, &[]);
        incoming(&mut bytes, 18081, &[]);
        append(&mut bytes, 18081, 0x18, b"GENOS_PONG");
        if close_shell {
            append(&mut bytes, 18081, 0x04, &[]);
        }
        append(&mut bytes, 18082, 0x12, &[]);
        incoming(&mut bytes, 18082, &[]);
        incoming(&mut bytes, 18082, b"GENOS_OW");
        incoming(&mut bytes, 18082, b"NER_CHILD");
        append(&mut bytes, 18082, 0x18, b"GENOS_OWNER_CHILD");
        bytes
    }
    #[test]
    fn payload_presence_without_live_owner_overlap_is_rejected() {
        assert!(verify(&capture(false)).is_ok());
        assert!(verify(&capture(true)).is_err());
    }
    #[test]
    fn unfragmented_or_reordered_child_request_is_rejected() {
        let bytes = capture(false);
        let prefix = bytes
            .windows(8)
            .position(|value| value == b"GENOS_OW")
            .unwrap();
        let suffix = bytes
            .windows(9)
            .position(|value| value == b"NER_CHILD")
            .unwrap();
        let mut missing = bytes.clone();
        missing[prefix] ^= 1;
        assert!(verify(&missing).is_err());
        let mut missing = bytes.clone();
        missing[suffix] ^= 1;
        assert!(verify(&missing).is_err());
        let mut reordered = bytes;
        let prefix_record = prefix - 54 - 16;
        let suffix_record = suffix - 54 - 16;
        let end = suffix + 9;
        reordered[prefix_record..end].rotate_left(suffix_record - prefix_record);
        assert!(verify(&reordered).is_err());
    }
    #[test]
    fn every_truncated_record_or_header_is_rejected_without_panicking() {
        let bytes = capture(false);
        for len in 0..bytes.len() {
            assert!(verify(&bytes[..len]).is_err());
        }
        let mut bad = bytes;
        bad[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(verify(&bad).is_err());
    }
}
