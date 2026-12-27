//! Local DNS witness for the interactive shell gate; no upstream resolver.
use std::{
    net::UdpSocket,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Debug, Default)]
pub struct Counts {
    sequence: usize,
    pub a: usize,
    pub aaaa: usize,
}

impl Counts {
    pub fn witnessed_udp6(&self) -> bool {
        self.sequence == 4
    }

    fn observe6(&mut self, query: &[u8]) {
        // Require the exact four ordered questions. Retries can't replace a
        // missing negative witness, even when the server deliberately drops it.
        let expected: &[u8] = match self.sequence {
            0 => b"\x05genos\x04test\0\0\x1c\0\x01",
            1 => b"\x05wrong\x04test\0\0\x1c\0\x01",
            2 => b"\x06silent\x04test\0\0\x1c\0\x01",
            3 => b"\x05genos\x04test\0\0\x01\0\x01",
            _ => return,
        };
        // The guest chooses each transaction ID; every other byte is fixed.
        if query.get(2..12) == Some(b"\x01\0\0\x01\0\0\0\0\0\0".as_slice())
            && query.get(12..) == Some(expected)
        {
            self.sequence += 1;
        }
    }
}

pub struct Fixture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<Counts, String>>>,
}

fn response(query: &[u8]) -> Option<Vec<u8>> {
    if query.len() < 17 || query[2..12] != [1, 0, 0, 1, 0, 0, 0, 0, 0, 0] {
        return None;
    }
    let mut offset = 12;
    let mut hostname = Vec::new();
    loop {
        let length = usize::from(*query.get(offset)?);
        offset += 1;
        if length == 0 {
            break;
        }
        if length > 63 {
            return None;
        }
        if !hostname.is_empty() {
            hostname.push(b'.');
        }
        hostname.extend_from_slice(query.get(offset..offset + length)?);
        offset += length;
    }
    let kind = match query.get(offset..) {
        Some([0, kind @ (1 | 28), 0, 1]) => *kind,
        _ => return None,
    };
    if ![b"genos.test".as_slice(), b"wrong.test", b"silent.test"].contains(&hostname.as_slice()) {
        return None;
    }
    if hostname == b"silent.test" {
        return None;
    }
    let mut reply = query.to_vec();
    reply[2..4].copy_from_slice(&[0x81, 0x80]);
    reply[6..8].copy_from_slice(&[0, 1]);
    // A compression pointer to the exact question; TTL60 and one address.
    let address: &[u8] = if kind == 1 {
        &[192, 0, 2, 42]
    } else {
        &[0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x42]
    };
    reply.extend_from_slice(&[0xc0, 12, 0, kind, 0, 1, 0, 0, 0, 60, 0, address.len() as u8]);
    reply.extend_from_slice(address);
    if hostname == b"wrong.test" {
        reply[0] ^= 1;
    }
    Some(reply)
}

impl Fixture {
    pub fn start(port: u16) -> Result<Self, String> {
        Self::bind("127.0.0.1", port)
    }

    pub fn start6(port: u16) -> Result<Self, String> {
        Self::bind("::1", port)
    }

    fn bind(host: &str, port: u16) -> Result<Self, String> {
        let socket =
            UdpSocket::bind((host, port)).map_err(|e| format!("bind C2 DNS witness: {e}"))?;
        Self::serve(socket)
    }
    fn serve(socket: UdpSocket) -> Result<Self, String> {
        socket
            .set_read_timeout(Some(Duration::from_millis(50)))
            .map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = thread::spawn(move || {
            let mut counts = Counts::default();
            let mut buffer = [0; 128];
            while !flag.load(Ordering::Relaxed) {
                match socket.recv_from(&mut buffer) {
                    Ok((length, peer)) => {
                        if peer.is_ipv6() {
                            counts.observe6(&buffer[..length]);
                        }
                        if let Some(reply) = response(&buffer[..length]) {
                            socket.send_to(&reply, peer).map_err(|e| e.to_string())?;
                            if buffer[length - 3] == 28 {
                                counts.aaaa += 1;
                            } else {
                                counts.a += 1;
                            }
                        }
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            Ok(counts)
        });
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    pub fn finish(mut self) -> Result<Counts, String> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread
            .take()
            .unwrap()
            .join()
            .map_err(|_| "DNS witness panicked".to_string())?
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ipv6_retries_cannot_replace_a_missing_question() {
        let mut counts = Counts::default();
        for (id, question) in [
            b"\x05genos\x04test\0\0\x1c\0\x01".as_slice(),
            b"\x05genos\x04test\0\0\x1c\0\x01",
            b"\x05wrong\x04test\0\0\x1c\0\x01",
            b"\x05genos\x04test\0\0\x01\0\x01",
            b"\x06silent\x04test\0\0\x1c\0\x01",
            b"\x05genos\x04test\0\0\x01\0\x01",
        ]
        .into_iter()
        .enumerate()
        {
            assert!(!counts.witnessed_udp6());
            let id = [0x47, id as u8];
            counts.observe6(&[id.as_slice(), b"\x01\0\0\x01\0\0\0\0\0\0", question].concat());
        }
        assert!(counts.witnessed_udp6());
    }

    #[test]
    fn ipv6_witness_requires_the_exact_header_and_question() {
        let query = b"\xa5\x5a\x01\0\0\x01\0\0\0\0\0\0\x05genos\x04test\0\0\x1c\0\x01";
        for length in 0..query.len() {
            let mut counts = Counts::default();
            counts.observe6(&query[..length]);
            assert_eq!(counts.sequence, 0);
        }
        for index in 2..query.len() {
            let mut changed = *query;
            changed[index] ^= 1;
            let mut counts = Counts::default();
            counts.observe6(&changed);
            assert_eq!(counts.sequence, 0, "byte {index}");
        }
        let mut counts = Counts::default();
        counts.observe6(&[query.as_slice(), b"\0"].concat());
        assert_eq!(counts.sequence, 0);
        counts.observe6(query);
        assert_eq!(counts.sequence, 1);
    }

    #[test]
    fn ipv6_witness_requires_an_ipv6_datagram() {
        let socket = UdpSocket::bind("[::1]:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let fixture = Fixture::serve(socket).unwrap();
        let client = UdpSocket::bind("[::1]:0").unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let query=b"\x47\x36\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x05genos\x04test\x00\x00\x1c\x00\x01";
        client.send_to(query, ("::1", port)).unwrap();
        let mut buf = [0; 128];
        let (len, peer) = client.recv_from(&mut buf).unwrap();
        assert!(peer.is_ipv6());
        assert_eq!(&buf[..len], response(query).unwrap());
        let counts = fixture.finish().unwrap();
        assert_eq!((counts.a, counts.aaaa), (0, 1));
    }

    #[test]
    fn aaaa_fixture_validates_type_truncation_and_negative_replies() {
        let mut query = vec![0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        query.extend_from_slice(b"\x05genos\x04test\0\0\x1c\0\x01");
        let reply = response(&query).unwrap();
        assert_eq!(
            &reply[reply.len() - 16..],
            &[0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x42]
        );
        assert_eq!(&reply[reply.len() - 26..reply.len() - 22], &[0, 28, 0, 1]);
        for length in 0..query.len() {
            assert!(response(&query[..length]).is_none());
        }
        let last = query.len() - 3;
        query[last] = 15;
        assert!(response(&query).is_none());
        query[last] = 28;
        query[13..18].copy_from_slice(b"wrong");
        assert_eq!(response(&query).unwrap()[0], 0x13);
        let mut silent = query[..12].to_vec();
        silent.extend_from_slice(b"\x06silent\x04test\0\0\x1c\0\x01");
        assert!(response(&silent).is_none());
    }

    #[test]
    fn fixture_requires_exact_question_and_exposes_foreign_transaction() {
        let mut query = vec![0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        query.extend_from_slice(b"\x05genos\x04test\0\0\x01\0\x01");
        let reply = response(&query).unwrap();
        assert_eq!(&reply[..2], &[0x12, 0x34]);
        assert_eq!(&reply[reply.len() - 4..], &[192, 0, 2, 42]);
        for n in 0..query.len() {
            assert!(response(&query[..n]).is_none());
        }
        query[13..18].copy_from_slice(b"wrong");
        assert_eq!(response(&query).unwrap()[0], 0x13);
        query[2] = 0x81;
        assert!(response(&query).is_none());
    }
}
