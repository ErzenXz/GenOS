//! Foreground pipeline syscall adapter; all ABI copy-outs use the shell data page.
use super::{addr_of_mut, append, append_u64, runtime, DATA, LINE_CAPACITY};
use genos_shell::{pipeline, pipeline_run as runner};
use runner::{Backend, Error, State};

const STATUS: &[u8] = static_text!(b"pipeline status=");

struct Native {
    console: u64,
    supervisor: u64,
}

fn count(value: u64, limit: usize) -> Result<usize, Error> {
    if value <= limit as u64 {
        Ok(value as usize)
    } else {
        Err(Error::Failed)
    }
}

fn stream_error(error: runtime::StreamError) -> Error {
    match error {
        runtime::StreamError::WouldBlock => Error::Pending,
        runtime::StreamError::BrokenPeer => Error::BrokenPeer,
        _ => Error::Failed,
    }
}

impl Backend for Native {
    fn pair(&mut self) -> Result<(u64, u64), Error> {
        runtime::stream_create()
            .map(|pair| (pair.reader, pair.writer))
            .map_err(stream_error)
    }

    fn spawn(&mut self, command: &[u8], reader: u64, writer: u64) -> Result<u64, Error> {
        let worker = matches!(
            command,
            b"cat" | b"slow" | b"take" | b"gen" | b"hold" | b"fault" | b"die"
        );
        let executable = runtime::executable_open(if worker { b"pipe" } else { command });
        if super::handle_error(executable) {
            return Err(Error::Failed);
        }
        let child = runtime::pipeline_spawn(self.supervisor, executable, command, reader, writer);
        let closed = runtime::close_handle(executable) == 0;
        if super::handle_error(child) {
            Err(Error::Failed)
        } else if !closed {
            self.kill(child);
            let _ = self.reap(child);
            Err(Error::Failed)
        } else {
            Ok(child)
        }
    }

    fn close(&mut self, handle: u64) -> bool {
        runtime::close_handle(handle) == 0
    }

    fn read(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, Error> {
        runtime::stream_read(handle, output).map_err(stream_error)
    }

    fn write(&mut self, handle: u64, input: &[u8]) -> Result<usize, Error> {
        runtime::stream_write(handle, input).map_err(stream_error)
    }

    fn open(&mut self, path: &[u8], output: bool, append: bool) -> Result<u64, Error> {
        let handle = if output {
            runtime::open_file_with_rights(
                path,
                runtime::FILE_RIGHT_READ | runtime::FILE_RIGHT_WRITE,
            )
        } else {
            runtime::open_file(path)
        };
        if super::handle_error(handle) {
            return Err(Error::Failed);
        }
        if output
            && !(if append {
                super::advance_to_end(handle)
            } else {
                runtime::truncate_handle(handle) == 0
            })
        {
            let _ = runtime::close_handle(handle);
            return Err(Error::Failed);
        }
        Ok(handle)
    }

    fn file_read(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, Error> {
        // SAFETY: the single shell thread exclusively owns this mapped ABI data
        // field for the synchronous copy-out; the reference does not escape.
        let buffer = unsafe { &mut *addr_of_mut!(DATA.file_buffer) };
        let capacity = output.len().min(buffer.len());
        let n = count(
            runtime::read_handle(handle, &mut buffer[..capacity]),
            capacity,
        )?;
        output[..n].copy_from_slice(&buffer[..n]);
        Ok(n)
    }

    fn output(&mut self, file: u64, bytes: &[u8]) -> Result<usize, Error> {
        if file != 0 {
            return count(runtime::write_handle(file, bytes), bytes.len());
        }
        let mut text = [0; LINE_CAPACITY];
        for (target, byte) in text.iter_mut().zip(bytes) {
            *target = if (b' '..=b'~').contains(byte) {
                *byte
            } else {
                b'.'
            };
        }
        count(
            runtime::console_write(
                self.console,
                &text[..bytes.len()],
                runtime::CONSOLE_LINE_OUTPUT,
            ),
            bytes.len(),
        )
    }

    fn state(&mut self, child: u64) -> Result<State, Error> {
        // SAFETY: exclusive shell-thread ownership of the mapped status field;
        // the synchronous syscall finishes before reading it or returning.
        let status = unsafe { &mut *addr_of_mut!(DATA.process_status) };
        if runtime::process_status(child, status) != super::process_status_size() {
            return Err(Error::Failed);
        }
        Ok(match status.state {
            runtime::PROCESS_EXITED | runtime::PROCESS_FAULTED | runtime::PROCESS_KILLED => {
                State::Done(status.exit_code as u8)
            }
            runtime::PROCESS_WAITING => State::Parked,
            runtime::PROCESS_SLEEPING => State::Sleeping,
            _ => State::Running,
        })
    }

    fn reap(&mut self, child: u64) -> Result<u8, Error> {
        // SAFETY: exclusive synchronous access to this process's mapped data.
        let status = unsafe { &mut *addr_of_mut!(DATA.process_status) };
        if runtime::process_reap(child, status) == super::process_status_size() {
            Ok(status.exit_code as u8)
        } else {
            Err(Error::Failed)
        }
    }

    fn kill(&mut self, child: u64) {
        let _ = runtime::process_kill(child);
    }

    fn cancel(&mut self, child: u64) -> bool {
        runtime::stream_cancel(child).is_ok()
    }

    fn interrupt(&mut self) -> bool {
        let _ = runtime::console_write(
            self.console,
            static_text!(b"pipeline parked"),
            runtime::CONSOLE_LINE_STATUS,
        );
        loop {
            // SAFETY: the foreground shell retains console ownership and alone
            // borrows its mapped input event until synchronous completion.
            let event = unsafe { &mut *addr_of_mut!(DATA.event) };
            if runtime::wait_input(event, runtime::INPUT_MASK_KEYBOARD)
                != core::mem::size_of::<runtime::UserInputEvent>() as u64
            {
                return true;
            }
            if event.kind == runtime::INPUT_KIND_KEY && event.code == runtime::KEY_CANCEL {
                return true;
            }
        }
    }

    fn pause(&mut self) {
        runtime::sleep(1);
    }

    fn peer_parked(&mut self) {
        let _ = runtime::console_write(
            self.console,
            static_text!(b"pipeline peer parked"),
            runtime::CONSOLE_LINE_STATUS,
        );
    }
}

fn number(console: u64, prefix: &[u8], number: usize) {
    let mut output = [0; LINE_CAPACITY];
    let mut length = 0;
    append(&mut output, &mut length, prefix);
    append_u64(&mut output, &mut length, number as u64);
    let _ = runtime::console_write(console, &output[..length], runtime::CONSOLE_LINE_STATUS);
}

#[inline(never)]
pub(super) fn execute(console: u64, supervisor: u64, line: &[u8]) {
    let report = match pipeline::parse(line) {
        Ok(plan)
            if runtime::check_compatibility(
                runtime::ABI_VERSION,
                runtime::IMAGE_LAYOUT_VERSION,
                runtime::FEATURE_STREAMS | runtime::FEATURE_PIPELINES,
            ) == 0 =>
        {
            runner::run(
                &plan,
                &mut Native {
                    console,
                    supervisor,
                },
            )
        }
        _ => {
            number(console, STATUS, 125);
            return;
        }
    };
    if let Some(stage) = report.failed_stage {
        number(
            console,
            static_text!(b"pipeline setup failed stage="),
            stage,
        );
    }
    if let Some(waits) = report.canceled_waits {
        number(console, static_text!(b"pipeline canceled waits="), waits);
    }
    if report.failed_stage.is_none() && report.stages[0].is_some() {
        let mut output = [0; LINE_CAPACITY];
        let mut length = 0;
        append(&mut output, &mut length, static_text!(b"pipeline stages="));
        for (index, code) in report.stages.iter().flatten().enumerate() {
            if index != 0 {
                append(&mut output, &mut length, b",");
            }
            append_u64(&mut output, &mut length, *code as u64);
        }
        let _ = runtime::console_write(console, &output[..length], runtime::CONSOLE_LINE_STATUS);
    }
    number(console, STATUS, report.status as usize);
}
