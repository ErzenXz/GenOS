//! Bounded byte-preserving workers shared by the installed pipeline executable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    WouldBlock,
    Canceled,
    BrokenPeer,
    Failed,
}

pub trait Io {
    fn read(&mut self, output: &mut [u8]) -> Result<usize, Error>;
    fn write(&mut self, input: &[u8]) -> Result<usize, Error>;
    fn wait(&mut self, writing: bool) -> Result<(), Error>;
    fn pause(&mut self, ticks: u64) -> Result<(), Error>;
    fn fault(&mut self) -> Result<(), Error>;
}

fn status(error: Error) -> u8 {
    match error {
        Error::Canceled => 130,
        Error::BrokenPeer => 141,
        _ => 2,
    }
}

#[inline(never)]
fn write_all(io: &mut impl Io, mut bytes: &[u8], budget: &mut usize) -> Result<(), Error> {
    while !bytes.is_empty() {
        charge(budget)?;
        match io.write(bytes) {
            Ok(count) if count != 0 && count <= bytes.len() => {
                bytes = bytes.get(count..).ok_or(Error::Failed)?
            }
            Ok(_) => return Err(Error::Failed),
            Err(Error::WouldBlock) => io.wait(true)?,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn charge(budget: &mut usize) -> Result<(), Error> {
    *budget = budget.checked_sub(1).ok_or(Error::Failed)?;
    Ok(())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Cat,
    Slow,
    Take,
    Gen,
    Hold,
    Fault,
    Die,
}

pub fn run(command: &[u8], io: &mut impl Io) -> u8 {
    let mode = match command {
        b"cat" => Mode::Cat,
        b"slow" => Mode::Slow,
        b"take" => Mode::Take,
        b"gen" => Mode::Gen,
        b"hold" => Mode::Hold,
        b"fault" => Mode::Fault,
        b"die" => Mode::Die,
        _ => return 2,
    };
    execute(mode, io).map_or_else(status, |()| if mode == Mode::Die { 7 } else { 0 })
}

fn execute(mode: Mode, io: &mut impl Io) -> Result<(), Error> {
    let mut budget = 65_536;
    let mut buffer = [0; 32];
    match mode {
        Mode::Gen => {
            let mut letter = b'a';
            for _ in 0..32 {
                for byte in &mut buffer {
                    *byte = letter;
                    letter = if letter == b'z' { b'a' } else { letter + 1 };
                }
                write_all(io, &buffer, &mut budget)?;
            }
            return Ok(());
        }
        Mode::Hold => {
            io.pause(10_000)?;
            return Err(Error::Failed);
        }
        Mode::Fault => {
            io.pause(100)?;
            return io.fault();
        }
        Mode::Die => {
            io.pause(100)?;
            return Ok(());
        }
        _ => {}
    }
    let mut remaining = 3;
    loop {
        charge(&mut budget)?;
        let capacity = match mode {
            Mode::Slow => 1,
            Mode::Take => remaining,
            _ => buffer.len(),
        };
        let count = match io.read(buffer.get_mut(..capacity).ok_or(Error::Failed)?) {
            Ok(count) if count <= capacity => count,
            Ok(_) => return Err(Error::Failed),
            Err(Error::WouldBlock) => {
                io.wait(false)?;
                continue;
            }
            Err(error) => return Err(error),
        };
        if count == 0 {
            return Ok(());
        }
        write_all(io, buffer.get(..count).ok_or(Error::Failed)?, &mut budget)?;
        if mode == Mode::Take {
            remaining -= count;
            if remaining == 0 {
                return Ok(());
            }
        } else if mode == Mode::Slow {
            io.pause(1)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct Fixture {
        input: VecDeque<u8>,
        output: Vec<u8>,
        reads: usize,
        writes: usize,
        waits: usize,
        pauses: usize,
        faults: usize,
        failure: Option<Error>,
        wait_failure: Option<Error>,
        last_pause: u64,
        invalid: bool,
        blocked: bool,
    }
    impl Fixture {
        fn new() -> Self {
            Self {
                input: (0..1024).map(|i| b'a' + (i % 26) as u8).collect(),
                output: Vec::new(),
                reads: 0,
                writes: 0,
                waits: 0,
                pauses: 0,
                faults: 0,
                failure: None,
                wait_failure: None,
                last_pause: 0,
                invalid: false,
                blocked: false,
            }
        }
    }
    impl Io for Fixture {
        fn read(&mut self, output: &mut [u8]) -> Result<usize, Error> {
            self.reads += 1;
            if self.invalid {
                return Ok(output.len() + 1);
            }
            if let Some(error) = self.failure {
                return Err(error);
            }
            if self.blocked {
                return Err(Error::WouldBlock);
            }
            let count = output.len().min(7).min(self.input.len());
            for byte in &mut output[..count] {
                *byte = self.input.pop_front().unwrap();
            }
            Ok(count)
        }
        fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
            self.writes += 1;
            if self.invalid {
                return Ok(0);
            }
            if let Some(error) = self.failure {
                return Err(error);
            }
            if self.blocked {
                return Err(Error::WouldBlock);
            }
            let count = bytes.len().min(3);
            self.output.extend_from_slice(&bytes[..count]);
            Ok(count)
        }
        fn wait(&mut self, _: bool) -> Result<(), Error> {
            self.waits += 1;
            self.wait_failure.or(self.failure).map_or(Ok(()), Err)
        }
        fn pause(&mut self, ticks: u64) -> Result<(), Error> {
            self.pauses += 1;
            self.last_pause = ticks;
            self.failure.map_or(Ok(()), Err)
        }
        fn fault(&mut self) -> Result<(), Error> {
            self.faults += 1;
            Err(Error::Failed)
        }
    }
    #[test]
    fn exact_oversized_relay_generation_and_slow_partial_io() {
        for mode in [b"cat".as_slice(), b"slow", b"gen"] {
            let mut io = Fixture::new();
            let expected: Vec<_> = io.input.iter().copied().collect();
            assert_eq!(run(mode, &mut io), 0);
            assert_eq!(io.output, expected);
            if mode == b"slow" {
                assert_eq!(io.pauses, 1024);
                assert_eq!(io.last_pause, 1);
            }
            if mode == b"gen" {
                assert_eq!(io.reads, 0);
            }
        }
    }
    #[test]
    fn early_exit_errors_and_invalid_counts_are_bounded() {
        let mut io = Fixture::new();
        assert_eq!(run(b"take", &mut io), 0);
        assert_eq!(io.input.len(), 1021);
        assert_eq!(io.output, b"abc");
        for mode in [b"cat".as_slice(), b"gen"] {
            for (error, code) in [
                (Error::Canceled, 130),
                (Error::BrokenPeer, 141),
                (Error::Failed, 2),
            ] {
                let mut io = Fixture::new();
                io.failure = Some(error);
                assert_eq!(run(mode, &mut io), code);
            }
            let mut io = Fixture::new();
            io.invalid = true;
            assert_eq!(run(mode, &mut io), 2);
        }
        assert_eq!(run(b"unknown", &mut Fixture::new()), 2);
    }
    #[test]
    fn repeated_false_readiness_exhausts_and_terminal_modes_pause() {
        for mode in [b"cat".as_slice(), b"gen"] {
            let mut io = Fixture::new();
            io.blocked = true;
            assert_eq!(run(mode, &mut io), 2);
            assert_eq!(io.waits, 65_536);
        }
        let mut io = Fixture::new();
        io.blocked = true;
        assert_eq!(run(b"fault", &mut io), 2);
        assert_eq!((io.faults, io.waits, io.pauses), (1, 0, 1));
        let mut io = Fixture::new();
        assert_eq!(run(b"hold", &mut io), 2);
        assert_eq!((io.reads, io.writes, io.pauses), (0, 0, 1));
        assert_eq!(io.last_pause, 10_000);
        let mut io = Fixture::new();
        assert_eq!(run(b"die", &mut io), 7);
        assert_eq!((io.reads, io.writes, io.last_pause), (0, 0, 100));
        for mode in [b"cat".as_slice(), b"gen"] {
            for (error, code) in [
                (Error::Canceled, 130),
                (Error::BrokenPeer, 141),
                (Error::Failed, 2),
            ] {
                let mut io = Fixture::new();
                io.blocked = true;
                io.wait_failure = Some(error);
                assert_eq!(run(mode, &mut io), code);
                assert_eq!(io.waits, 1);
            }
        }
    }
}
