//! Fixed work counts for host-timed serial performance samples. No guest clock
//! conversion or per-syscall latency is inferred from command wall time.
use genos_user_runtime::{StreamError, UserStreamPair, PING_REPLY};

const _: () = assert!(genos_user_runtime::STREAM_BUFFER_CAPACITY == 32);

pub trait Io {
    fn ping(&mut self) -> u64;
    fn create(&mut self) -> Result<UserStreamPair, StreamError>;
    fn read(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, StreamError>;
    fn write(&mut self, handle: u64, input: &[u8]) -> Result<usize, StreamError>;
    fn close(&mut self, handle: u64) -> Result<(), StreamError>;
    fn mark(&mut self, message: &[u8]);
}

pub fn run(io: &mut impl Io) -> bool {
    run_ping(io) && run_stream(io)
}

pub fn run_ping(io: &mut impl Io) -> bool {
    io.mark(b"PERF_BEGIN timing=host_serial_wall");
    for _ in 0..128 {
        if io.ping() != PING_REPLY {
            return false;
        }
    }
    io.mark(b"PERF_SYSCALL operations=128 correct=true");
    true
}

pub fn run_stream(io: &mut impl Io) -> bool {
    let Ok(pair) = io.create() else {
        return false;
    };
    let succeeded = stream_work(io, pair);
    // Attempt both closes even after a failed operation or close.
    let reader_closed = io.close(pair.reader).is_ok();
    let writer_closed = io.close(pair.writer).is_ok();
    if !succeeded || !reader_closed || !writer_closed {
        return false;
    }
    let mut byte = [0];
    if io.read(pair.reader, &mut byte) != Err(StreamError::InvalidArgument)
        || io.write(pair.writer, &byte) != Err(StreamError::InvalidArgument)
    {
        return false;
    }
    let Ok(reused) = io.create() else {
        return false;
    };
    let reader_closed = io.close(reused.reader).is_ok();
    let writer_closed = io.close(reused.writer).is_ok();
    if !reader_closed || !writer_closed {
        return false;
    }
    io.mark(b"PERF_CHECKS capacity=32 full=blocked empty=blocked stale=denied cleanup=reused");
    true
}

fn stream_work(io: &mut impl Io, pair: UserStreamPair) -> bool {
    let input = [0x5a; 32];
    let mut output = [0; 32];
    if io.read(pair.reader, &mut output) != Err(StreamError::WouldBlock)
        || io.write(pair.writer, &input) != Ok(32)
        || io.write(pair.writer, &input[..1]) != Err(StreamError::WouldBlock)
        || io.read(pair.reader, &mut output) != Ok(32)
        || output != input
    {
        return false;
    }
    io.mark(b"PERF_STREAM_BEGIN");
    for _ in 0..128 {
        if io.write(pair.writer, &input) != Ok(32)
            || io.read(pair.reader, &mut output) != Ok(32)
            || output != input
        {
            return false;
        }
    }
    io.mark(b"PERF_STREAM rounds=128 bytes=4096 correct=true");
    true
}

/// One compatibility exchange owns its transport work until response/FIN or
/// the existing bounded failure path; no socket capability escapes the call.
pub trait NetIo {
    fn exchange(&mut self, tcp: bool, input: &[u8], output: &mut [u8]) -> u64;
    fn mark(&mut self, message: &[u8]);
}

pub fn run_network(io: &mut impl NetIo) -> bool {
    run_protocol(io, false) && run_protocol(io, true)
}

pub fn run_protocol(io: &mut impl NetIo, tcp: bool) -> bool {
    let input = [b'Z'; 128];
    let mut output = [0; 128];
    io.mark(if tcp {
        b"PERF_TCP_BEGIN"
    } else {
        b"PERF_UDP_BEGIN"
    });
    for _ in 0..8 {
        output.fill(0);
        if io.exchange(tcp, &input, &mut output) != 128 || output != input {
            return false;
        }
    }
    io.mark(if tcp {
        b"PERF_TCP rounds=8 bytes=1024 correct=true"
    } else {
        b"PERF_UDP rounds=8 bytes=1024 correct=true"
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    struct Fake {
        buffer: Vec<u8>,
        live: bool,
        creates: usize,
        closes: Vec<u64>,
        calls: usize,
        fail: usize,
        corrupt: bool,
    }
    impl Fake {
        fn new(fail: usize) -> Self {
            Self {
                buffer: Vec::new(),
                live: false,
                creates: 0,
                closes: Vec::new(),
                calls: 0,
                fail,
                corrupt: false,
            }
        }
        fn failing(&mut self) -> bool {
            self.calls += 1;
            self.calls == self.fail
        }
    }
    impl Io for Fake {
        fn ping(&mut self) -> u64 {
            if self.failing() {
                0
            } else {
                PING_REPLY
            }
        }
        fn create(&mut self) -> Result<UserStreamPair, StreamError> {
            if self.failing() {
                return Err(StreamError::Unavailable);
            }
            assert!(!self.live);
            self.live = true;
            self.creates += 1;
            Ok(UserStreamPair {
                reader: 1,
                writer: 2,
            })
        }
        fn read(&mut self, _: u64, output: &mut [u8]) -> Result<usize, StreamError> {
            if self.failing() {
                return Err(StreamError::Unavailable);
            }
            if !self.live {
                return Err(StreamError::InvalidArgument);
            }
            if self.buffer.is_empty() {
                return Err(StreamError::WouldBlock);
            }
            let count = output.len().min(self.buffer.len());
            output[..count].copy_from_slice(&self.buffer[..count]);
            self.buffer.drain(..count);
            if self.corrupt {
                output[0] ^= 1;
            }
            Ok(count)
        }
        fn write(&mut self, _: u64, input: &[u8]) -> Result<usize, StreamError> {
            if self.failing() {
                return Err(StreamError::Unavailable);
            }
            if !self.live {
                return Err(StreamError::InvalidArgument);
            }
            if self.buffer.len() == 32 {
                return Err(StreamError::WouldBlock);
            }
            let count = input.len().min(32 - self.buffer.len());
            self.buffer.extend_from_slice(&input[..count]);
            Ok(count)
        }
        fn close(&mut self, handle: u64) -> Result<(), StreamError> {
            self.closes.push(handle);
            if self.closes.len().is_multiple_of(2) {
                self.live = false;
                self.buffer.clear();
            }
            if self.failing() {
                Err(StreamError::Unavailable)
            } else {
                Ok(())
            }
        }
        fn mark(&mut self, _: &[u8]) {}
    }
    #[test]
    fn fixed_work_validates_capacity_data_stale_handles_and_reuse() {
        let mut io = Fake::new(0);
        assert!(run(&mut io));
        assert_eq!(io.creates, 2);
        assert_eq!(io.closes, [1, 2, 1, 2]);
        assert!(!io.live);
    }
    #[test]
    fn every_injected_syscall_failure_rejects_and_attempts_owned_cleanup() {
        let mut success = Fake::new(0);
        assert!(run(&mut success));
        for fail in 1..=success.calls {
            let mut io = Fake::new(fail);
            assert!(!run(&mut io), "call {fail}");
            assert_eq!(io.closes.len(), io.creates * 2, "call {fail}");
            assert!(!io.live);
        }
    }
    #[test]
    fn corrupt_bytes_reject_and_close_both_ends() {
        let mut io = Fake::new(0);
        io.corrupt = true;
        assert!(!run(&mut io));
        assert_eq!(io.closes, [1, 2]);
        assert!(!io.live);
    }
    struct Echo {
        calls: usize,
        fail: usize,
        corrupt: usize,
        markers: Vec<Vec<u8>>,
    }
    impl NetIo for Echo {
        fn exchange(&mut self, tcp: bool, input: &[u8], output: &mut [u8]) -> u64 {
            assert_eq!(tcp, self.calls >= 8);
            assert_eq!(input, [b'Z'; 128]);
            self.calls += 1;
            if self.calls == self.fail {
                return u64::MAX;
            }
            output.copy_from_slice(input);
            if self.calls == self.corrupt {
                output[127] ^= 1;
            }
            128
        }
        fn mark(&mut self, message: &[u8]) {
            self.markers.push(message.to_vec());
        }
    }
    #[test]
    fn network_checks_every_exchange_and_rejects_each_failure_or_corruption() {
        let mut io = Echo {
            calls: 0,
            fail: 0,
            corrupt: 0,
            markers: Vec::new(),
        };
        assert!(run_network(&mut io));
        assert_eq!(io.calls, 16);
        assert_eq!(io.markers.len(), 4);
        for call in 1..=16 {
            for corrupt in [false, true] {
                let mut io = Echo {
                    calls: 0,
                    fail: if corrupt { 0 } else { call },
                    corrupt: if corrupt { call } else { 0 },
                    markers: Vec::new(),
                };
                assert!(!run_network(&mut io));
                assert_eq!(io.calls, call);
                assert!(!io
                    .markers
                    .iter()
                    .any(|line| line.starts_with(b"PERF_TCP rounds=")));
            }
        }
    }
    #[test]
    fn isolated_ping_and_stream_preserve_work_counts_and_failure_cleanup() {
        for (probe, expected) in [
            (run_ping as fn(&mut Fake) -> bool, 128),
            (run_stream as fn(&mut Fake) -> bool, 268),
        ] {
            let mut io = Fake::new(0);
            assert!(probe(&mut io));
            assert_eq!(io.calls, expected);
            for fail in 1..=expected {
                let mut io = Fake::new(fail);
                assert!(!probe(&mut io), "call {fail}");
                assert_eq!(io.closes.len(), io.creates * 2);
                assert!(!io.live);
            }
        }
    }

    struct ProtocolEcho {
        tcp: bool,
        calls: usize,
        fail: usize,
        corrupt: bool,
    }
    impl NetIo for ProtocolEcho {
        fn exchange(&mut self, tcp: bool, input: &[u8], output: &mut [u8]) -> u64 {
            assert_eq!(tcp, self.tcp);
            assert_eq!(input, [b'Z'; 128]);
            self.calls += 1;
            if self.calls == self.fail {
                if !self.corrupt {
                    return 127;
                }
                output.fill(0);
            } else {
                output.copy_from_slice(input);
            }
            128
        }
        fn mark(&mut self, _: &[u8]) {}
    }
    #[test]
    fn isolated_network_phases_admit_only_selected_protocol_and_exact_responses() {
        for tcp in [false, true] {
            let mut io = ProtocolEcho {
                tcp,
                calls: 0,
                fail: 0,
                corrupt: false,
            };
            assert!(run_protocol(&mut io, tcp));
            assert_eq!(io.calls, 8);
            for fail in 1..=8 {
                for corrupt in [false, true] {
                    let mut io = ProtocolEcho {
                        tcp,
                        calls: 0,
                        fail,
                        corrupt,
                    };
                    assert!(!run_protocol(&mut io, tcp));
                    assert_eq!(io.calls, fail);
                }
            }
        }
    }
}
