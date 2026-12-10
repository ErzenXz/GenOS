//! External byte source/sink adapters for the cooperative pipeline component.
use crate::{
    pipeline::{Progress, Stage, StageIo},
    stream::StreamError,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Input,
    Output,
}

/// Backend owns its opened resource. Output preparation selects truncate or
/// append before polling. Even a failed open is followed by close for rollback.
/// Operations must be bounded and nonblocking, return partial counts, and never
/// return a count beyond the supplied buffer. Zero read is EOF; zero nonempty
/// write is an error. This interface itself grants no filesystem authority.
pub trait RedirectIo {
    fn open(&mut self, direction: Direction, append: bool) -> Result<(), u8>;
    fn read(&mut self, output: &mut [u8]) -> Result<usize, u8>;
    fn write(&mut self, input: &[u8]) -> Result<usize, u8>;
    fn close(&mut self);
}

pub struct Redirect<T: RedirectIo> {
    backend: T,
    direction: Direction,
    append: bool,
    bytes: [u8; 32],
    offset: usize,
    len: usize,
}

impl<T: RedirectIo> Redirect<T> {
    pub fn new(backend: T, direction: Direction, append: bool) -> Self {
        Self {
            backend,
            direction,
            append,
            bytes: [0; 32],
            offset: 0,
            len: 0,
        }
    }
}

impl<T: RedirectIo> Stage for Redirect<T> {
    fn start(&mut self) -> Result<(), u8> {
        self.backend.open(self.direction, self.append)
    }
    fn poll(&mut self, io: &mut StageIo<'_>) -> Progress {
        if self.offset == self.len {
            self.offset = 0;
            let read = match self.direction {
                Direction::Input => self.backend.read(&mut self.bytes),
                Direction::Output => match io.read(&mut self.bytes) {
                    Ok(n) => Ok(n),
                    Err(StreamError::WouldBlock) => return Progress::Pending,
                    Err(_) => Err(1),
                },
            };
            match read {
                Ok(0) => return Progress::Exit(0),
                Ok(n) if n <= self.bytes.len() => self.len = n,
                Ok(_) => return Progress::Exit(1),
                Err(status) => return Progress::Exit(status.max(1)),
            }
        }
        let pending = &self.bytes[self.offset..self.len];
        let written = match self.direction {
            Direction::Input => match io.write(pending) {
                Ok(n) => Ok(n),
                Err(StreamError::WouldBlock) => return Progress::Pending,
                Err(StreamError::BrokenPeer) => return Progress::Exit(141),
                Err(_) => Err(1),
            },
            Direction::Output => self.backend.write(pending),
        };
        match written {
            Ok(n) if n > 0 && n <= pending.len() => self.offset += n,
            Ok(_) => return Progress::Exit(1),
            Err(status) => return Progress::Exit(status.max(1)),
        }
        Progress::Pending
    }
    fn stop(&mut self) {
        self.bytes.fill(0);
        self.backend.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{Pipeline, PipelineError};
    use std::{cell::RefCell, rc::Rc, vec::Vec};

    #[derive(Default)]
    struct State {
        bytes: Vec<u8>,
        closes: usize,
        opens: usize,
    }
    struct Backend {
        state: Rc<RefCell<State>>,
        cursor: usize,
        fail_open: bool,
        fail_io: bool,
        bad_count: bool,
    }
    impl RedirectIo for Backend {
        fn open(&mut self, direction: Direction, append: bool) -> Result<(), u8> {
            let mut state = self.state.borrow_mut();
            state.opens += 1;
            if self.fail_open {
                return Err(9);
            }
            if direction == Direction::Output && !append {
                state.bytes.clear();
            }
            Ok(())
        }
        fn read(&mut self, output: &mut [u8]) -> Result<usize, u8> {
            if self.fail_io {
                return Err(8);
            }
            if self.bad_count {
                return Ok(output.len() + 1);
            }
            let state = self.state.borrow();
            let n = output.len().min(state.bytes.len() - self.cursor);
            output[..n].copy_from_slice(&state.bytes[self.cursor..self.cursor + n]);
            self.cursor += n;
            Ok(n)
        }
        fn write(&mut self, input: &[u8]) -> Result<usize, u8> {
            if self.fail_io {
                return Err(6);
            }
            if self.bad_count {
                return Ok(0);
            }
            let n = input.len().min(3);
            self.state.borrow_mut().bytes.extend_from_slice(&input[..n]);
            Ok(n)
        }
        fn close(&mut self) {
            self.state.borrow_mut().closes += 1;
        }
    }
    fn backend(bytes: Vec<u8>) -> Backend {
        Backend {
            state: Rc::new(RefCell::new(State {
                bytes,
                ..State::default()
            })),
            cursor: 0,
            fail_open: false,
            fail_io: false,
            bad_count: false,
        }
    }
    fn run(source: Backend, sink: Backend, append: bool) -> u8 {
        let source_state = source.state.clone();
        let sink_state = sink.state.clone();
        let mut job = Pipeline::new([
            Redirect::new(source, Direction::Input, false),
            Redirect::new(sink, Direction::Output, append),
        ])
        .unwrap();
        for _ in 0..10000 {
            if let Some(status) = job.step() {
                assert_eq!(source_state.borrow().closes, 1);
                assert_eq!(sink_state.borrow().closes, 1);
                return status;
            }
        }
        panic!("redirection failed to return");
    }
    #[test]
    fn redirected_transfer_retries_partial_writes_and_truncates_or_appends() {
        for append in [false, true] {
            let expected: Vec<u8> = (0..1024).map(|n| n as u8).collect();
            let source = backend(expected.clone());
            let sink = backend(std::vec![99]);
            let output = sink.state.clone();
            assert_eq!(run(source, sink, append), 0);
            let mut result = Vec::new();
            if append {
                result.push(99);
            }
            result.extend_from_slice(&expected);
            assert_eq!(output.borrow().bytes, result);
        }
    }
    #[test]
    fn failed_open_closes_both_attempted_resources() {
        let source = backend(std::vec![1; 100]);
        let mut sink = backend(Vec::new());
        sink.fail_open = true;
        let states = [source.state.clone(), sink.state.clone()];
        let result = Pipeline::new([
            Redirect::new(source, Direction::Input, false),
            Redirect::new(sink, Direction::Output, false),
        ]);
        assert!(matches!(
            result,
            Err(PipelineError::Start {
                stage: 1,
                status: 9
            })
        ));
        assert!(states.iter().all(|s| s.borrow().closes == 1));
    }
    #[test]
    fn read_write_and_invalid_count_failures_return_and_close() {
        for bad_count in [false, true] {
            let source = backend(std::vec![1; 1024]);
            let mut sink = backend(Vec::new());
            sink.fail_io = !bad_count;
            sink.bad_count = bad_count;
            assert_eq!(run(source, sink, false), if bad_count { 1 } else { 6 });
            let mut source = backend(std::vec![1; 1024]);
            source.fail_io = !bad_count;
            source.bad_count = bad_count;
            // Last-stage semantics: upstream failure becomes drained EOF.
            assert_eq!(run(source, backend(Vec::new()), false), 0);
        }
    }
}
