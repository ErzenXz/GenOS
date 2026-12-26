//! Bounded UDP DNS for interactive and validation clients.
//! A and AAAA records are independent of the IP family carrying the query.
//! CNAME resolution, EDNS and TCP fallback are outside this small client.

const ID: [u8; 2] = [0x47, 0x45];
const NAME: &[u8] = b"\x07example\x03com\0";
pub const QUERY_LEN: usize = 29;
/// The owned UDP ABI admits 128 bytes, including the DNS header and question.
pub const MAX_HOSTNAME_LEN: usize = 110;
const PACKET_CAPACITY: usize = 128;
const WAIT_TICKS: u64 = 200;

/// Apply the same bounded hostname policy without constructing a wire query.
pub fn valid_hostname(hostname: &[u8]) -> bool {
    if hostname.len() > MAX_HOSTNAME_LEN {
        return false;
    }
    let mut label_len = 0u8;
    let mut last_alphanumeric = false;
    for &byte in hostname {
        if byte == b'.' {
            if !last_alphanumeric {
                return false;
            }
            label_len = 0;
            last_alphanumeric = false;
        } else {
            let alphanumeric = byte.is_ascii_alphanumeric();
            if !alphanumeric && (byte != b'-' || label_len == 0) {
                return false;
            }
            label_len += 1;
            if label_len > 63 {
                return false;
            }
            last_alphanumeric = alphanumeric;
        }
    }
    last_alphanumeric
}

// Avoid linking the formatting machinery of a slice-length panic in the
// one-page DNS6 SDK image. All destinations are checked before writing.
fn copy_bytes(output: &mut [u8], input: &[u8]) -> Option<()> {
    let dst = output.get_mut(..input.len())?;
    for (slot, byte) in dst.iter_mut().zip(input) {
        *slot = *byte;
    }
    Some(())
}

fn encoded_name(hostname: &[u8], output: &mut [u8; 112]) -> Option<usize> {
    if !valid_hostname(hostname) {
        return None;
    }
    let mut cursor = 0;
    for label in hostname.split(|byte| *byte == b'.') {
        *output.get_mut(cursor)? = label.len() as u8;
        cursor += 1;
        copy_bytes(output.get_mut(cursor..)?, label)?;
        cursor += label.len();
    }
    *output.get_mut(cursor)? = 0;
    Some(cursor + 1)
}

/// Invalid names or short buffers leave output unchanged. Only ASCII DNS host
/// labels are supported; IDNA, search domains and trailing root dots are absent.
pub fn query_name(hostname: &[u8], id: u16, kind: RecordType, output: &mut [u8]) -> Option<usize> {
    let mut encoded = [0; 112];
    let length = encoded_name(hostname, &mut encoded)?;
    query_encoded(&encoded[..length], id, kind, output)
}

fn query_encoded(encoded: &[u8], id: u16, kind: RecordType, output: &mut [u8]) -> Option<usize> {
    let length = encoded.len();
    let total = 16 + length;
    let output = output.get_mut(..total)?;
    let (header, question) = output.split_at_mut(12);
    let id = id.to_be_bytes();
    copy_bytes(header, &[id[0], id[1], 1, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let (name, tail) = question.split_at_mut(length);
    copy_bytes(name, encoded)?;
    copy_bytes(tail, &[0, kind as u8, 0, 1])?;
    Some(total)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecordType {
    A = 1,
    Aaaa = 28,
}

/// A short output leaves the caller's buffer untouched.
#[inline]
pub fn query(kind: RecordType, output: &mut [u8]) -> Option<usize> {
    let output = output.get_mut(..QUERY_LEN)?;
    output.copy_from_slice(b"GE\x01\0\0\x01\0\0\0\0\0\0\x07example\x03com\0\0\x01\0\x01");
    output[26] = kind as u8;
    Some(QUERY_LEN)
}

#[inline]
fn word(packet: &[u8], offset: usize) -> Option<u16> {
    let bytes = packet.get(offset..)?.get(..2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

// Decode no more than 128 labels/pointers and 255 expanded bytes. Backward-only
// compression pointers and the traversal budget bound malformed pointer cycles.
fn name(packet: &[u8], start: usize, expected: &[u8]) -> Option<(usize, bool)> {
    let mut cursor = start;
    let mut end = 0;
    let mut expanded = 0usize;
    let mut matches = true;
    for _ in 0..128 {
        let length = *packet.get(cursor)?;
        if length & 0xc0 == 0xc0 {
            let target = usize::from(word(packet, cursor)? & 0x3fff);
            if target >= cursor || target < 12 {
                return None;
            }
            if end == 0 {
                end = cursor.checked_add(2)?;
            }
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
        matches &= expected
            .get(expanded..expanded_end)
            .is_some_and(|expected| expected.eq_ignore_ascii_case(label));
        expanded = expanded_end;
        if length == 0 {
            return Some((
                if end == 0 { next } else { end },
                matches && expanded == expected.len(),
            ));
        }
        cursor = next;
    }
    None
}

/// Borrow the four A or sixteen AAAA address bytes only after validating all
/// declared records. The caller retains ownership of the complete packet.
#[inline]
pub fn first_address(packet: &[u8], kind: RecordType) -> Option<&[u8]> {
    address(packet, ID, NAME, kind)
}

/// The complete declared packet and exact transaction/question must validate.
pub fn first_address_for<'a>(
    packet: &'a [u8],
    hostname: &[u8],
    id: u16,
    kind: RecordType,
) -> Option<&'a [u8]> {
    let mut encoded = [0; 112];
    let length = encoded_name(hostname, &mut encoded)?;
    address(packet, id.to_be_bytes(), &encoded[..length], kind)
}

fn address<'a>(
    packet: &'a [u8],
    id: [u8; 2],
    expected: &[u8],
    kind: RecordType,
) -> Option<&'a [u8]> {
    if packet.len() > 512
        || packet.get(..2)? != id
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
    let (question_end, matches) = name(packet, 12, expected)?;
    if !matches
        || word(packet, question_end)? != kind as u16
        || word(packet, question_end + 2)? != 1
    {
        return None;
    }
    let mut cursor = question_end + 4;
    let mut result = None;
    for record in 0..records {
        let (header, matches) = name(packet, cursor, expected)?;
        let record_type = word(packet, header)?;
        let class = word(packet, header + 2)?;
        let length = usize::from(word(packet, header + 8)?);
        let start = header.checked_add(10)?;
        cursor = start.checked_add(length)?;
        let data = packet.get(start..cursor)?;
        if record < answers && matches && record_type == kind as u16 && class == 1 {
            let expected_length = match kind {
                RecordType::A => 4,
                RecordType::Aaaa => 16,
            };
            if data.len() != expected_length {
                return None;
            }
            if result.is_none() {
                result = Some(data);
            }
        }
    }
    if cursor != packet.len() {
        return None;
    }
    result
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Address {
    pub bytes: [u8; 16],
    pub len: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LookupError {
    InvalidName,
    Unavailable,
    TimedOut,
    MalformedResponse,
}

trait Transport<S = u32> {
    fn open(&mut self, protocol: u64) -> u64;
    fn connect(&mut self, handle: u64, server: S, port: u16) -> u64;
    fn send(&mut self, handle: u64, query: &[u8]) -> u64;
    fn wait(&mut self, handle: u64) -> u64;
    fn receive(&mut self, handle: u64, output: &mut [u8]) -> u64;
    fn close(&mut self, handle: u64) -> u64;
}

struct RuntimeTransport;
trait Server: Copy {
    fn valid(self, port: u16) -> bool;
    const PROTOCOL: u64;
    fn connect(self, handle: u64, port: u16) -> u64;
}
impl Server for u32 {
    fn valid(self, _: u16) -> bool {
        self != 0
    }
    const PROTOCOL: u64 = genos_user_runtime::SOCKET_PROTOCOL_UDP;
    fn connect(self, handle: u64, port: u16) -> u64 {
        genos_user_runtime::socket_connect(handle, self, port)
    }
}
impl Server for [u8; 16] {
    fn valid(self, port: u16) -> bool {
        self != [0; 16] || port == 53
    }
    const PROTOCOL: u64 = genos_user_runtime::SOCKET_PROTOCOL_UDP6;
    fn connect(self, handle: u64, port: u16) -> u64 {
        genos_user_runtime::socket_connect6(handle, self, port)
    }
}
impl<S: Server> Transport<S> for RuntimeTransport {
    fn open(&mut self, protocol: u64) -> u64 {
        genos_user_runtime::socket_open(protocol)
    }
    fn connect(&mut self, handle: u64, server: S, port: u16) -> u64 {
        server.connect(handle, port)
    }
    fn send(&mut self, handle: u64, query: &[u8]) -> u64 {
        genos_user_runtime::socket_send(handle, query)
    }
    fn wait(&mut self, handle: u64) -> u64 {
        use genos_user_runtime as runtime;
        runtime::socket_wait(
            handle,
            runtime::SOCKET_READY_READABLE | runtime::SOCKET_READY_ERROR,
            WAIT_TICKS,
        )
    }
    fn receive(&mut self, handle: u64, output: &mut [u8]) -> u64 {
        genos_user_runtime::socket_receive(handle, output)
    }
    fn close(&mut self, handle: u64) -> u64 {
        genos_user_runtime::socket_close(handle)
    }
}

/// One owned UDP request, one bounded scheduler wait and no application retry.
/// The caller must supply a syscall-writable ABI buffer (128 bytes minimum).
/// Malformed/foreign replies fail the lookup; no CNAME, EDNS or TCP fallback.
/// Transaction IDs distinguish requests but do not provide entropy/authentication.
pub fn lookup(
    server: u32,
    hostname: &[u8],
    id: u16,
    kind: RecordType,
    buffer: &mut [u8],
) -> Result<Address, LookupError> {
    lookup_at(server, 53, hostname, id, kind, buffer)
}

pub fn lookup_at(
    server: u32,
    port: u16,
    hostname: &[u8],
    id: u16,
    kind: RecordType,
    buffer: &mut [u8],
) -> Result<Address, LookupError> {
    lookup_with(
        &mut RuntimeTransport,
        server,
        port,
        hostname,
        id,
        kind,
        buffer,
    )
}

/// An unspecified server on port 53 selects the current RDNSS lease.
pub fn lookup6(
    server: [u8; 16],
    port: u16,
    hostname: &[u8],
    id: u16,
    kind: RecordType,
    buffer: &mut [u8],
) -> Result<Address, LookupError> {
    lookup_with(
        &mut RuntimeTransport,
        server,
        port,
        hostname,
        id,
        kind,
        buffer,
    )
}

/// One native argument: [a:]NAME[@32_HEX_DIGITS:PORT]. Default AAAA.
pub fn udp6_arguments(input: &[u8]) -> Option<([u8; 16], u16, &[u8], RecordType)> {
    let (input, kind) = match input.strip_prefix(b"a:") {
        Some(name) => (name, RecordType::A),
        None => (input, RecordType::Aaaa),
    };
    let mut server = [0; 16];
    let mut port = 53;
    let mut fields = input.split(|&b| b == b'@');
    let name = fields.next()?;
    if let Some(endpoint) = fields.next() {
        if fields.next().is_some() || endpoint.get(32) != Some(&b':') {
            return None;
        }
        fn digit(b: u8) -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                _ => None,
            }
        }
        for (byte, pair) in server.iter_mut().zip(endpoint.get(..32)?.chunks_exact(2)) {
            *byte = digit(pair[0])? * 16 + digit(pair[1])?;
        }
        port = 0u16;
        for &b in endpoint.get(33..)? {
            if !b.is_ascii_digit() {
                return None;
            }
            port = port.checked_mul(10)?.checked_add(u16::from(b - b'0'))?;
        }
        if port == 0 || server == [0; 16] {
            return None;
        }
    }
    Some((server, port, name, kind))
}

fn lookup_with<S: Server, T: Transport<S>>(
    transport: &mut T,
    server: S,
    port: u16,
    hostname: &[u8],
    id: u16,
    kind: RecordType,
    buffer: &mut [u8],
) -> Result<Address, LookupError> {
    let buffer = buffer
        .get_mut(..PACKET_CAPACITY)
        .ok_or(LookupError::Unavailable)?;
    let mut encoded = [0; 112];
    let name_length = encoded_name(hostname, &mut encoded).ok_or(LookupError::InvalidName)?;
    let expected = &encoded[..name_length];
    let length = query_encoded(expected, id, kind, buffer).ok_or(LookupError::InvalidName)?;
    let received = exchange_with(transport, S::PROTOCOL, server, port, length, buffer)?;
    let bytes = address(&buffer[..received], id.to_be_bytes(), expected, kind)
        .ok_or(LookupError::MalformedResponse)?;
    let mut address = Address {
        bytes: [0; 16],
        len: bytes.len(),
    };
    copy_bytes(&mut address.bytes, bytes).ok_or(LookupError::MalformedResponse)?;
    Ok(address)
}

/// Send one bounded request, wait once and receive once through an exact owned
/// socket. The caller supplies a syscall-writable ABI buffer; all exits after
/// successful open close that socket, cancelling any outstanding request.
pub fn exchange(
    protocol: u64,
    server: u32,
    port: u16,
    payload_len: usize,
    buffer: &mut [u8],
) -> Result<usize, LookupError> {
    exchange_with(
        &mut RuntimeTransport,
        protocol,
        server,
        port,
        payload_len,
        buffer,
    )
}

fn exchange_with<S: Server, T: Transport<S>>(
    transport: &mut T,
    protocol: u64,
    server: S,
    port: u16,
    length: usize,
    buffer: &mut [u8],
) -> Result<usize, LookupError> {
    use genos_user_runtime as runtime;
    if !server.valid(port)
        || port == 0
        || length == 0
        || length > PACKET_CAPACITY
        || length > buffer.len()
    {
        return Err(LookupError::Unavailable);
    }
    let handle = transport.open(protocol);
    if handle >= runtime::ERROR_UNSUPPORTED_VERSION {
        return Err(LookupError::Unavailable);
    }
    let result = (|| {
        if transport.connect(handle, server, port) != 0
            || transport.send(handle, &buffer[..length]) != length as u64
        {
            return Err(LookupError::Unavailable);
        }
        let readiness = transport.wait(handle);
        if readiness == runtime::ERROR_TIMED_OUT {
            return Err(LookupError::TimedOut);
        }
        if readiness >= runtime::ERROR_UNSUPPORTED_VERSION
            || readiness & runtime::SOCKET_READY_READABLE == 0
        {
            return Err(LookupError::Unavailable);
        }
        let received = transport.receive(handle, buffer);
        if received > buffer.len() as u64 {
            return Err(LookupError::Unavailable);
        }
        Ok(received as usize)
    })();
    if transport.close(handle) != 0 {
        return Err(LookupError::Unavailable);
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
        for (kind, data) in [
            (RecordType::A, &[10, 0, 2, 2][..]),
            (RecordType::Aaaa, &[0x20; 16][..]),
        ] {
            let packet = response(kind, data);
            assert_eq!(first_address(&packet, kind), Some(data));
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
            Some(&[0x20; 16][..])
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
            Some(&[10, 0, 2, 2][..])
        );
    }

    #[test]
    fn arbitrary_hostname_transaction_and_question_are_bound() {
        let host = b"www.GenOS-test.example";
        let mut query = [0; 128];
        let size = query_name(host, 0x1234, RecordType::A, &mut query).unwrap();
        let mut packet = query[..size].to_vec();
        packet[2] = 0x81;
        packet[3] = 0x80;
        packet[7] = 1;
        packet.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 1, 0, 4, 10, 0, 2, 2]);
        assert_eq!(
            first_address_for(&packet, host, 0x1234, RecordType::A),
            Some(&[10, 0, 2, 2][..])
        );
        assert_eq!(
            first_address_for(&packet, host, 0x1235, RecordType::A),
            None
        );
        assert_eq!(
            first_address_for(&packet, b"other.example", 0x1234, RecordType::A),
            None
        );
        assert_eq!(
            first_address_for(&packet, host, 0x1234, RecordType::Aaaa),
            None
        );
        for end in 0..packet.len() {
            assert_eq!(
                first_address_for(&packet[..end], host, 0x1234, RecordType::A),
                None
            );
        }
    }

    #[test]
    fn hostname_preflight_preserves_label_total_and_ascii_boundaries() {
        let mut longest = [b'a'; 110];
        longest[63] = b'.';
        let mut excessive = [b'a'; 111];
        excessive[63] = b'.';
        for host in [b"A-9.b2".as_slice(), &[b'a'; 63], &longest] {
            assert!(valid_hostname(host));
        }
        for host in [
            b"".as_slice(),
            b".a",
            b"a.",
            b"a..b",
            b"-a",
            b"a-",
            b"a.-b",
            b"a-.b",
            &[b'a'; 64],
            &excessive,
        ] {
            assert!(!valid_hostname(host), "{host:?}");
        }
        for byte in 0..=255u8 {
            assert_eq!(valid_hostname(&[byte]), byte.is_ascii_alphanumeric());
            assert_eq!(
                valid_hostname(&[b'a', byte, b'a']),
                byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.'
            );
        }
    }

    #[test]
    fn hostname_and_output_exhaustion_leave_output_unchanged() {
        for host in [
            b"".as_slice(),
            b".a",
            b"a.",
            b"a..b",
            b"-a",
            b"a-",
            b"a_b",
            b"a\n",
            &[b'a'; 64],
            &[b'a'; 111],
        ] {
            let mut output = [0xaa; 128];
            assert_eq!(query_name(host, 1, RecordType::A, &mut output), None);
            assert_eq!(output, [0xaa; 128]);
        }
        let mut longest = [b'a'; MAX_HOSTNAME_LEN];
        longest[63] = b'.';
        let mut output = [0xaa; 128];
        assert_eq!(
            query_name(&longest, 1, RecordType::Aaaa, &mut output),
            Some(128)
        );
        for capacity in 0..128 {
            let mut output = [0xaa; 128];
            assert_eq!(
                query_name(&longest, 1, RecordType::Aaaa, &mut output[..capacity]),
                None
            );
            assert_eq!(output, [0xaa; 128]);
        }
    }

    struct FakeTransport {
        fail: usize,
        step: usize,
        closed: usize,
        reply: Vec<u8>,
        timeout: bool,
    }

    impl FakeTransport {
        fn new(fail: usize) -> Self {
            Self {
                fail,
                step: 0,
                closed: 0,
                reply: response(RecordType::A, &[10, 0, 2, 2]),
                timeout: false,
            }
        }
        fn advance(&mut self, success: u64) -> u64 {
            self.step += 1;
            if self.fail == self.step {
                genos_user_runtime::ERROR_UNAVAILABLE
            } else {
                success
            }
        }
    }

    impl Transport for FakeTransport {
        fn open(&mut self, protocol: u64) -> u64 {
            assert_eq!(protocol, genos_user_runtime::SOCKET_PROTOCOL_UDP);
            self.advance(123)
        }
        fn connect(&mut self, handle: u64, server: u32, port: u16) -> u64 {
            assert_eq!((handle, server, port), (123, 1, 53));
            self.advance(0)
        }
        fn send(&mut self, handle: u64, query: &[u8]) -> u64 {
            assert_eq!(handle, 123);
            assert_eq!(query.len(), QUERY_LEN);
            assert_eq!(query[26], self.reply[26]);
            self.advance(query.len() as u64)
        }
        fn wait(&mut self, handle: u64) -> u64 {
            assert_eq!(handle, 123);
            if self.timeout {
                genos_user_runtime::ERROR_TIMED_OUT
            } else {
                self.advance(genos_user_runtime::SOCKET_READY_READABLE)
            }
        }
        fn receive(&mut self, handle: u64, output: &mut [u8]) -> u64 {
            assert_eq!(handle, 123);
            output[..self.reply.len()].copy_from_slice(&self.reply);
            self.advance(self.reply.len() as u64)
        }
        fn close(&mut self, handle: u64) -> u64 {
            assert_eq!(handle, 123);
            self.closed += 1;
            self.advance(0)
        }
    }

    struct V6(FakeTransport);
    impl Transport<[u8; 16]> for V6 {
        fn open(&mut self, protocol: u64) -> u64 {
            assert_eq!(protocol, genos_user_runtime::SOCKET_PROTOCOL_UDP6);
            self.0.advance(123)
        }
        fn connect(&mut self, h: u64, server: [u8; 16], port: u16) -> u64 {
            assert_eq!((h, server, port), (123, [0xfd; 16], 53));
            self.0.advance(0)
        }
        fn send(&mut self, h: u64, q: &[u8]) -> u64 {
            self.0.send(h, q)
        }
        fn wait(&mut self, h: u64) -> u64 {
            self.0.wait(h)
        }
        fn receive(&mut self, h: u64, out: &mut [u8]) -> u64 {
            self.0.receive(h, out)
        }
        fn close(&mut self, h: u64) -> u64 {
            self.0.close(h)
        }
    }

    #[test]
    fn udp6_native_endpoint_and_owned_dns_cleanup() {
        let name = b"example.com".as_slice();
        assert_eq!(
            udp6_arguments(name),
            Some(([0; 16], 53, name, RecordType::Aaaa))
        );
        assert_eq!(
            udp6_arguments(b"a:example.com@fdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfd:53"),
            Some(([0xfd; 16], 53, name, RecordType::A))
        );
        for bad in [
            b"x@".as_slice(),
            b"x@fd::1:53",
            b"x@fdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfd:65536",
            b"x@fdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfd:0",
            b"x@fdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfd:53@x",
        ] {
            assert!(udp6_arguments(bad).is_none());
        }
        for kind in [RecordType::A, RecordType::Aaaa] {
            let run = |v: &mut V6| {
                lookup_with(
                    v,
                    [0xfd; 16],
                    53,
                    name,
                    u16::from_be_bytes(ID),
                    kind,
                    &mut [0; 128],
                )
            };
            let mut v = V6(FakeTransport::new(0));
            let bytes = &[0x42; 16][..if kind == RecordType::A { 4 } else { 16 }];
            v.0.reply = response(kind, bytes);
            for fail in 1..=6 {
                v.0.fail = fail;
                v.0.step = 0;
                v.0.closed = 0;
                assert_eq!(run(&mut v), Err(LookupError::Unavailable));
                assert_eq!(v.0.closed, usize::from(fail != 1));
            }
            v.0.fail = 0;
            v.0.closed = 0;
            v.0.timeout = true;
            assert_eq!(run(&mut v), Err(LookupError::TimedOut));
            v.0.timeout = false;
            v.0.reply[0] ^= 1;
            assert_eq!(run(&mut v), Err(LookupError::MalformedResponse));
            v.0.reply[0] ^= 1;
            assert_eq!(&run(&mut v).unwrap().bytes[..bytes.len()], bytes);
            assert_eq!(v.0.closed, 3);
        }
    }

    fn run(transport: &mut FakeTransport, kind: RecordType) -> Result<Address, LookupError> {
        lookup_with(
            transport,
            1,
            53,
            b"example.com",
            u16::from_be_bytes(ID),
            kind,
            &mut [0; 128],
        )
    }

    #[test]
    fn lookup_closes_after_each_failure_timeout_malformed_and_success() {
        for kind in [RecordType::A, RecordType::Aaaa] {
            let expected: &[u8] = if kind == RecordType::A {
                &[10, 0, 2, 2]
            } else {
                &[0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x42]
            };
            let transport = || {
                let mut transport = FakeTransport::new(0);
                transport.reply = response(kind, expected);
                transport
            };
            for fail in 1..=6 {
                let mut transport = transport();
                transport.fail = fail;
                assert_eq!(
                    run(&mut transport, kind),
                    Err(LookupError::Unavailable),
                    "{kind:?} step {fail}"
                );
                assert_eq!(transport.closed, usize::from(fail != 1));
            }
            let mut timed_out = transport();
            timed_out.timeout = true;
            assert_eq!(run(&mut timed_out, kind), Err(LookupError::TimedOut));
            assert_eq!(timed_out.closed, 1);
            let mut malformed = transport();
            malformed.reply[0] ^= 1;
            assert_eq!(
                run(&mut malformed, kind),
                Err(LookupError::MalformedResponse)
            );
            assert_eq!(malformed.closed, 1);
            let mut success = transport();
            let address = run(&mut success, kind).unwrap();
            assert_eq!(&address.bytes[..address.len], expected);
            assert_eq!(success.closed, 1);
        }
    }

    #[test]
    fn invalid_lookup_does_not_acquire_a_socket() {
        let mut transport = FakeTransport::new(0);
        for (server, host, capacity, expected) in [
            (0, b"example.com".as_slice(), 128, LookupError::Unavailable),
            (1, b"bad..name", 128, LookupError::InvalidName),
            (1, b"example.com", 127, LookupError::Unavailable),
        ] {
            assert_eq!(
                lookup_with(
                    &mut transport,
                    server,
                    53,
                    host,
                    1,
                    RecordType::A,
                    &mut [0; 128][..capacity]
                ),
                Err(expected)
            );
            assert_eq!(transport.step, 0);
            assert_eq!(transport.closed, 0);
        }
    }
}

#[cfg(test)]
#[path = "dns_tests.rs"]
mod wire_tests;
