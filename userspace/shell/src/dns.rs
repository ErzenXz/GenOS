//! Bounded UDP DNS for the validation client's `example.com` lookup.
//! A and AAAA records are independent of the IP family carrying the query.
//! CNAME resolution, EDNS and TCP fallback are outside this small client.

const ID: [u8; 2] = [0x47, 0x45];
const NAME: &[u8] = b"\x07example\x03com\0";
pub const QUERY_LEN: usize = 29;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecordType {
    A = 1,
    Aaaa = 28,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Address {
    V4([u8; 4]),
    V6([u8; 16]),
}

/// A short output leaves the caller's buffer untouched.
pub fn query(kind: RecordType, output: &mut [u8]) -> Option<usize> {
    let output = output.get_mut(..QUERY_LEN)?;
    output.fill(0);
    output[..2].copy_from_slice(&ID);
    output[2] = 1; // Recursion desired.
    output[5] = 1;
    output[12..25].copy_from_slice(NAME);
    output[26] = kind as u8;
    output[28] = 1;
    Some(QUERY_LEN)
}

fn word(packet: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        packet
            .get(offset..offset.checked_add(2)?)?
            .try_into()
            .ok()?,
    ))
}

// Decode no more than 128 labels/pointers and 255 expanded bytes. Backward-only
// compression pointers and the traversal budget bound malformed pointer cycles.
fn name(packet: &[u8], start: usize) -> Option<(usize, bool)> {
    let mut cursor = start;
    let mut end = None;
    let mut expanded = 0usize;
    let mut matches = true;
    for _ in 0..128 {
        let length = *packet.get(cursor)?;
        if length & 0xc0 == 0xc0 {
            let target = usize::from(word(packet, cursor)? & 0x3fff);
            if target >= cursor || target < 12 {
                return None;
            }
            end.get_or_insert(cursor.checked_add(2)?);
            cursor = target;
            continue;
        }
        if length & 0xc0 != 0 {
            return None;
        }
        let next = cursor.checked_add(1 + usize::from(length))?;
        let label = packet.get(cursor..next)?;
        let expanded_end = expanded
            .checked_add(label.len())
            .filter(|end| *end <= 255)?;
        matches &= NAME
            .get(expanded..expanded_end)
            .is_some_and(|expected| expected.eq_ignore_ascii_case(label));
        expanded = expanded_end;
        if length == 0 {
            return Some((end.unwrap_or(next), matches && expanded == NAME.len()));
        }
        cursor = next;
    }
    None
}

/// Return a matching direct answer only after validating all declared records.
pub fn first_address(packet: &[u8], kind: RecordType) -> Option<Address> {
    if packet.len() > 512
        || packet.get(..2)? != ID
        || word(packet, 2)? & 0xfa0f != 0x8000
        || word(packet, 4)? != 1
    {
        return None;
    }
    let answers = usize::from(word(packet, 6)?);
    let records = answers
        .checked_add(usize::from(word(packet, 8)?))?
        .checked_add(usize::from(word(packet, 10)?))?;
    if records > 32 {
        return None;
    }
    let (question_end, matches) = name(packet, 12)?;
    if !matches
        || word(packet, question_end)? != kind as u16
        || word(packet, question_end + 2)? != 1
    {
        return None;
    }
    let mut cursor = question_end + 4;
    let mut result = None;
    for record in 0..records {
        let (header, matches) = name(packet, cursor)?;
        let record_type = word(packet, header)?;
        let class = word(packet, header + 2)?;
        let length = usize::from(word(packet, header + 8)?);
        let start = header.checked_add(10)?;
        cursor = start.checked_add(length)?;
        let data = packet.get(start..cursor)?;
        if record < answers && matches && record_type == kind as u16 && class == 1 {
            let address = match kind {
                RecordType::A => Address::V4(data.try_into().ok()?),
                RecordType::Aaaa => Address::V6(data.try_into().ok()?),
            };
            if result.is_none() {
                result = Some(address);
            }
        }
    }
    if cursor != packet.len() {
        return None;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn response(kind: RecordType, data: &[u8]) -> Vec<u8> {
        let mut packet = [0; QUERY_LEN];
        query(kind, &mut packet).unwrap();
        let mut packet = packet.to_vec();
        packet[2] = 0x81;
        packet[3] = 0x80;
        packet[7] = 1;
        packet.extend_from_slice(&[
            0xc0,
            12,
            0,
            kind as u8,
            0,
            1,
            0,
            0,
            0,
            60,
            0,
            data.len() as u8,
        ]);
        packet.extend_from_slice(data);
        packet
    }

    #[test]
    fn preserves_a_query_and_builds_aaaa_without_partial_output() {
        let mut packet = [0xaa; QUERY_LEN];
        assert_eq!(query(RecordType::A, &mut packet), Some(29));
        assert_eq!(
            &packet,
            b"GE\x01\0\0\x01\0\0\0\0\0\0\x07example\x03com\0\0\x01\0\x01"
        );
        assert_eq!(query(RecordType::Aaaa, &mut packet), Some(29));
        assert_eq!(&packet[25..], &[0, 28, 0, 1]);
        for capacity in 0..QUERY_LEN {
            let mut short = [0xaa; QUERY_LEN];
            assert_eq!(query(RecordType::Aaaa, &mut short[..capacity]), None);
            assert_eq!(short, [0xaa; QUERY_LEN]);
        }
    }

    #[test]
    fn accepts_a_and_aaaa_and_rejects_every_truncation() {
        for (kind, data, expected) in [
            (
                RecordType::A,
                &[10, 0, 2, 2][..],
                Address::V4([10, 0, 2, 2]),
            ),
            (RecordType::Aaaa, &[0x20; 16][..], Address::V6([0x20; 16])),
        ] {
            let packet = response(kind, data);
            assert_eq!(first_address(&packet, kind), Some(expected));
            for end in 0..packet.len() {
                assert_eq!(first_address(&packet[..end], kind), None, "prefix {end}");
            }
            let other = if kind == RecordType::A {
                RecordType::Aaaa
            } else {
                RecordType::A
            };
            assert_eq!(first_address(&packet, other), None);
        }
    }

    #[test]
    fn rejects_foreign_questions_headers_and_record_lengths() {
        let valid = response(RecordType::Aaaa, &[0x20; 16]);
        for (offset, value) in [
            (0, 0),
            (2, 1),
            (2, 0x89),
            (2, 0x83),
            (3, 0x83),
            (5, 2),
            (13, b'z'),
            (26, 1),
            (28, 2),
            (32, 1),
            (34, 2),
        ] {
            let mut packet = valid.clone();
            packet[offset] = value;
            assert_eq!(
                first_address(&packet, RecordType::Aaaa),
                None,
                "offset {offset}"
            );
        }
        for length in [0, 4, 15, 17] {
            assert_eq!(
                first_address(
                    &response(RecordType::Aaaa, &std::vec![1; length]),
                    RecordType::Aaaa
                ),
                None
            );
        }
    }

    #[test]
    fn accepts_uncompressed_case_insensitive_owner_and_skips_foreign_answers() {
        let mut packet = response(RecordType::Aaaa, &[0x20; 16]);
        packet.splice(29..31, NAME.iter().copied());
        packet[13] = b'E';
        packet[30] = b'E';
        assert_eq!(
            first_address(&packet, RecordType::Aaaa),
            Some(Address::V6([0x20; 16]))
        );
        packet[30] = b'z';
        assert_eq!(first_address(&packet, RecordType::Aaaa), None);
    }

    #[test]
    fn rejects_bad_compression_and_record_budget_then_recovers() {
        let valid = response(RecordType::A, &[10, 0, 2, 2]);
        for pointer in [0, 11, 29, 30, 255] {
            let mut packet = valid.clone();
            packet[30] = pointer;
            assert_eq!(first_address(&packet, RecordType::A), None);
        }
        for label in [0x40, 0x80, 63] {
            let mut packet = valid.clone();
            packet[29] = label;
            assert_eq!(first_address(&packet, RecordType::A), None);
        }
        let mut packet = valid.clone();
        packet[7] = 33;
        assert_eq!(first_address(&packet, RecordType::A), None);
        packet = valid.clone();
        packet[9] = 1; // A matched answer cannot hide a truncated authority record.
        assert_eq!(first_address(&packet, RecordType::A), None);
        packet = valid.clone();
        packet.resize(513, 0);
        assert_eq!(first_address(&packet, RecordType::A), None);
        assert_eq!(
            first_address(&valid, RecordType::A),
            Some(Address::V4([10, 0, 2, 2]))
        );
    }
}
